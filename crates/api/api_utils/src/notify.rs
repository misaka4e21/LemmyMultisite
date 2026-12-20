use crate::{
  context::LemmyContext, plugins::plugin_hook_notification,
  utils::check_local_user_banned_or_deleted,
};
use lemmy_db_schema::{
  impls::presence::community_site_exists,
  source::{
    comment::Comment,
    community::{Community, CommunityActions},
    instance::InstanceActions,
    modlog::Modlog,
    notification::{Notification, NotificationInsertForm},
    person::{Person, PersonActions},
    post::{Post, PostActions},
  },
  traits::{ApubActor, Blockable},
};
use lemmy_db_schema_file::{
  PersonId,
  enums::{CommunityNotificationsMode, NotificationType, PostNotificationsMode},
};
use lemmy_db_views_comment::CommentView;
use lemmy_db_views_community_moderator::CommunityPersonBanView;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_post::PostView;
use lemmy_db_views_private_message::PrivateMessageView;
use lemmy_db_views_site::SiteView;
use lemmy_diesel_utils::{dburl::DbUrl, traits::Crud};
use lemmy_email::notifications::{NotificationEmailData, send_notification_email};
use lemmy_utils::{
  error::{LemmyErrorType, LemmyResult},
  spawn_try_task,
  utils::mention::scrape_text_for_mentions,
};
use std::{
  collections::HashSet,
  hash::{Hash, Hasher},
};
use url::Url;

#[derive(derive_new::new, Debug, Clone)]
pub struct NotifyData {
  pub post: Post,
  pub creator: Person,
  pub community: Community,
  #[new(value = "None")]
  pub comment: Option<Comment>,
  #[new(value = "false")]
  pub do_send_email: bool,
  #[new(value = "None")]
  pub apub_mentions: Option<Vec<Person>>,
}

struct CollectedNotifyData<'a> {
  recipient_id: PersonId,
  local_url: DbUrl,
  data: NotificationEmailData<'a>,
  kind: NotificationType,
}

/// For PartialEq and Hash, we only need to compare recipient id and object url.
impl<'a> PartialEq for CollectedNotifyData<'a> {
  fn eq(&self, other: &CollectedNotifyData<'_>) -> bool {
    self.recipient_id == other.recipient_id && self.local_url == other.local_url
  }
}

impl<'a> Hash for CollectedNotifyData<'a> {
  fn hash<H: Hasher>(&self, state: &mut H) {
    self.recipient_id.hash(state);
    self.local_url.hash(state);
  }
}

impl<'a> Eq for CollectedNotifyData<'a> {}

impl NotifyData {
  /// Scans the post/comment content for mentions, then sends notifications via db and email
  /// to mentioned users and parent creator. Spawns a task for background processing.
  pub fn send(self, context: &LemmyContext) {
    let context = context.clone();
    spawn_try_task(self.send_internal(context))
  }

  /// Logic for send(), in separate function so it can run serially in tests.
  pub async fn send_internal(self, context: LemmyContext) -> LemmyResult<()> {
    // Use set so that notifications are unique per user and object.
    let collected: HashSet<_> = [
      self.notify_parent_creator(&context).await?,
      self.notify_mentions(&context).await?,
      self.notify_subscribers(&context).await?,
    ]
    .into_iter()
    .flatten()
    .collect();

    let mut forms = vec![];
    for c in collected {
      // Dont get notified about own actions
      if self.creator.id == c.recipient_id {
        continue;
      }

      let Ok(user_view) = LocalUserView::read_person(&mut context.pool(), c.recipient_id).await
      else {
        // is a remote user, ignore
        continue;
      };
      if check_local_user_banned_or_deleted(&user_view).is_err() {
        continue;
      }

      if self
        .check_notifications_allowed(c.recipient_id, &context)
        .await
        .is_err()
      {
        continue;
      };

      if check_recipient_can_view(&user_view, &self, &context)
        .await
        .is_err()
      {
        continue;
      }

      forms.push(if let Some(comment) = &self.comment {
        NotificationInsertForm::new_comment(comment, c.recipient_id, c.kind)
      } else {
        NotificationInsertForm::new_post(&self.post, c.recipient_id, c.kind)
      });

      if self.do_send_email {
        send_notification_email(
          user_view,
          c.local_url,
          c.data,
          &context.site_view()?.local_site,
          context.settings(),
        );
      }
    }
    if !forms.is_empty() {
      let notifications = Notification::create(&mut context.pool(), &forms).await?;
      plugin_hook_notification(notifications, &context).await?;
    }

    Ok(())
  }

  async fn check_notifications_allowed(
    &self,
    potential_blocker_id: PersonId,
    context: &LemmyContext,
  ) -> LemmyResult<()> {
    let pool = &mut context.pool();
    // TODO: this needs too many queries for each user
    PersonActions::read_block(pool, potential_blocker_id, self.creator.id).await?;
    InstanceActions::read_communities_block(pool, potential_blocker_id, self.community.instance_id)
      .await?;
    InstanceActions::read_persons_block(pool, potential_blocker_id, self.creator.instance_id)
      .await?;
    CommunityActions::read_block(pool, potential_blocker_id, self.post.community_id).await?;
    let post_notifications = PostActions::read(pool, self.post.id, potential_blocker_id)
      .await
      .ok()
      .and_then(|a| a.notifications)
      .unwrap_or_default();
    let community_notifications =
      CommunityActions::read(pool, self.community.id, potential_blocker_id)
        .await
        .ok()
        .and_then(|a| a.notifications)
        .unwrap_or_default();
    if post_notifications == PostNotificationsMode::Mute
      || community_notifications == CommunityNotificationsMode::Mute
    {
      // The specific error type is irrelevant
      return Err(LemmyErrorType::NotFound.into());
    }

    Ok(())
  }

  fn content(&self) -> String {
    if let Some(comment) = self.comment.as_ref() {
      comment.content.clone()
    } else {
      self.post.body.clone().unwrap_or_default()
    }
  }

  fn link(&self, context: &LemmyContext) -> LemmyResult<Url> {
    if let Some(comment) = self.comment.as_ref() {
      Ok(comment.local_url(&context.protocol_and_hostname())?)
    } else {
      Ok(self.post.local_url(&context.protocol_and_hostname())?)
    }
  }

  async fn notify_parent_creator<'a>(
    &'a self,
    context: &LemmyContext,
  ) -> LemmyResult<Vec<CollectedNotifyData<'a>>> {
    let Some(comment) = self.comment.as_ref() else {
      return Ok(vec![]);
    };

    // Get the parent data
    let (parent_creator_id, parent_comment) =
      if let Some(parent_comment_id) = comment.parent_comment_id() {
        let parent_comment = Comment::read(&mut context.pool(), parent_comment_id).await?;
        (parent_comment.creator_id, Some(parent_comment))
      } else {
        (self.post.creator_id, None)
      };

    Ok(vec![CollectedNotifyData {
      recipient_id: parent_creator_id,
      local_url: comment.local_url(&context.protocol_and_hostname())?.into(),
      data: NotificationEmailData::Reply {
        comment,
        person: &self.creator,
        parent_comment,
        post: &self.post,
      },
      kind: NotificationType::Reply,
    }])
  }

  async fn notify_mentions<'a>(
    &'a self,
    context: &LemmyContext,
  ) -> LemmyResult<Vec<CollectedNotifyData<'a>>> {
    let mentions = if let Some(apub_mentions) = self.apub_mentions.clone() {
      apub_mentions
    } else {
      let scraped = scrape_text_for_mentions(&self.content())
        .into_iter()
        .filter(|m| m.is_local(context.hostname()) && m.name.ne(&self.creator.name));
      let mut persons = vec![];
      for m in scraped {
        let Ok(Some(p)) = Person::read_from_name(
          &mut context.pool(),
          &m.name,
          None,
          context.tenant().map(|tenant| tenant.local_site().id),
          false,
        )
        .await
        else {
          // Ignore error if user is remote
          continue;
        };
        persons.push(p);
      }
      persons
    };

    let mut res = vec![];
    for mention in mentions {
      res.push(CollectedNotifyData {
        recipient_id: mention.id,
        local_url: self.link(context)?.into(),
        data: NotificationEmailData::Mention {
          content: self.content().clone(),
          person: &self.creator,
        },
        kind: NotificationType::Mention,
      })
    }
    Ok(res)
  }

  async fn notify_subscribers<'a>(
    &'a self,
    context: &LemmyContext,
  ) -> LemmyResult<Vec<CollectedNotifyData<'a>>> {
    let is_post = self.comment.is_none();
    let subscribers = vec![
      PostActions::list_subscribers(self.post.id, &mut context.pool()).await?,
      CommunityActions::list_subscribers(self.post.community_id, is_post, &mut context.pool())
        .await?,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();

    let mut res = vec![];
    for recipient_id in subscribers {
      let d = if let Some(comment) = &self.comment {
        NotificationEmailData::PostSubscribed {
          post: &self.post,
          comment,
        }
      } else {
        NotificationEmailData::CommunitySubscribed {
          community: &self.community,
          post: &self.post,
        }
      };
      res.push(CollectedNotifyData {
        recipient_id,
        local_url: self.link(context)?.into(),
        data: d,
        kind: NotificationType::Subscribed,
      });
    }

    Ok(res)
  }
}

async fn check_recipient_can_view(
  user_view: &LocalUserView,
  data: &NotifyData,
  context: &LemmyContext,
) -> LemmyResult<()> {
  check_local_user_banned_or_deleted(user_view)?;
  let pool = &mut context.pool();
  let site_id = user_view.local_user.local_site_id;
  if !community_site_exists(pool, site_id, data.community.id).await? {
    return Err(LemmyErrorType::NotFound.into());
  }
  CommunityPersonBanView::check(pool, user_view.person.id, data.community.id).await?;
  InstanceActions::check_ban(pool, user_view.person.id, data.community.instance_id).await?;
  PostView::read(
    pool,
    data.post.id,
    Some(&user_view.local_user),
    user_view.person.instance_id,
    false,
  )
  .await?;
  if let Some(comment) = &data.comment {
    CommentView::read(
      pool,
      comment.id,
      Some(&user_view.local_user),
      user_view.person.instance_id,
    )
    .await?;
  }
  Ok(())
}

pub fn notify_private_message(view: &PrivateMessageView, is_create: bool, context: &LemmyContext) {
  let view = view.clone();
  let context = context.clone();
  spawn_try_task(async move { notify_private_message_internal(&view, is_create, &context).await })
}
async fn notify_private_message_internal(
  view: &PrivateMessageView,
  is_create: bool,
  context: &LemmyContext,
) -> LemmyResult<()> {
  let Ok(local_recipient) =
    LocalUserView::read_person(&mut context.pool(), view.recipient.id).await
  else {
    return Ok(());
  };

  let form = NotificationInsertForm::new_private_message(&view.private_message);
  let notifications = Notification::create(&mut context.pool(), &[form]).await?;

  if is_create {
    plugin_hook_notification(notifications, context).await?;
    let site_view = match context.tenant() {
      Some(tenant) => tenant.site_view.clone(),
      None => SiteView::read_by_hostname(&mut context.pool(), context.hostname()).await?,
    };
    if !site_view.local_site.email_notifications_disabled {
      let d = NotificationEmailData::PrivateMessage {
        sender: &view.creator,
        content: &view.private_message.content,
      };
      send_notification_email(
        local_recipient,
        view
          .private_message
          .local_url(&context.protocol_and_hostname())?,
        d,
        &site_view.local_site,
        context.settings(),
      );
    }
  }
  Ok(())
}

pub fn notify_mod_action(actions: Vec<Modlog>, context: &LemmyContext) {
  // Mod actions should notify the target person. If there is no target person then also no
  // notification. This means each mod action can only notify a single person (eg it is not possible
  // to notify all community mods when a community gets removed).
  let actions: Vec<_> = actions
    .into_iter()
    .filter(|a| a.target_person_id.is_some())
    .collect();
  if actions.is_empty() {
    return;
  }

  let context = context.clone();
  spawn_try_task(async move {
    for action in actions {
      let Some(target_id) = action.target_person_id else {
        continue;
      };
      let Ok(local_recipient) = LocalUserView::read_person(&mut context.pool(), target_id).await
      else {
        continue;
      };

      let form = NotificationInsertForm::new_mod_action(&action, local_recipient.person.id);
      let notifications = Notification::create(&mut context.pool(), &[form]).await?;
      plugin_hook_notification(notifications, &context).await?;

      let modlog_url = format!(
        "{}/modlog?userId={}&actionType={}",
        context.protocol_and_hostname(),
        local_recipient.person.id.0,
        action.kind
      );
      let d = NotificationEmailData::ModAction {
        kind: action.kind,
        reason: action.reason.as_deref(),
        is_revert: action.is_revert,
      };
      send_notification_email(
        local_recipient,
        Url::parse(&modlog_url)?.into(),
        d,
        &context.site_view()?.local_site,
        context.settings(),
      );
    }
    Ok(())
  })
}

#[cfg(test)]
#[expect(clippy::indexing_slicing)]
mod tests {
  use crate::{
    context::LemmyContext,
    notify::{NotifyData, check_recipient_can_view, notify_private_message_internal},
  };
  use diesel::{ExpressionMethods, QueryDsl};
  use diesel_async::RunQueryDsl;
  use lemmy_db_schema::{
    NotificationTypeFilter, assert_length,
    source::{
      comment::{Comment, CommentInsertForm},
      community::{Community, CommunityActions, CommunityFollowerForm, CommunityInsertForm},
      instance::{Instance, InstanceActions, InstancePersonsBlockForm},
      local_site::{LocalSite, LocalSiteInsertForm},
      local_site_rate_limit::{LocalSiteRateLimit, LocalSiteRateLimitInsertForm},
      local_user::{LocalUser, LocalUserInsertForm},
      notification::{Notification, NotificationInsertForm},
      person::{Person, PersonActions, PersonBlockForm, PersonInsertForm, PersonUpdateForm},
      post::{Post, PostActions, PostInsertForm},
      private_message::{PrivateMessage, PrivateMessageInsertForm, PrivateMessageUpdateForm},
      site::{Site, SiteUpsertForm},
    },
    traits::{Blockable, Followable},
  };
  use lemmy_db_schema_file::{
    PersonId,
    enums::{
      CommunityFollowerState, CommunityVisibility, NotificationType, PostNotificationsMode,
    },
    schema::notification,
  };
  use lemmy_db_views_local_user::LocalUserView;
  use lemmy_db_views_notification::{NotificationData, NotificationView, impls::NotificationQuery};
  use lemmy_db_views_private_message::PrivateMessageView;
  use lemmy_diesel_utils::{
    connection::{DbPool, build_db_pool_for_tests, get_conn},
    traits::Crud,
  };
  use lemmy_utils::error::LemmyResult;
  use pretty_assertions::assert_eq;
  use serial_test::serial;

  struct Data {
    instance: Instance,
    timmy: LocalUserView,
    sara: LocalUserView,
    jessica: Person,
    community: Community,
    timmy_post: Post,
    jessica_post: Post,
    timmy_comment: Comment,
    local_site_id: lemmy_db_schema_file::newtypes::LocalSiteId,
    domain: String,
    remote_instance: Instance,
  }

  async fn init_data(pool: &mut DbPool<'_>) -> LemmyResult<Data> {
    let domain = format!("notification-{}.test", uuid::Uuid::new_v4());
    let instance = Instance::read_or_create(pool, &domain).await?;
    let site = Site::create(
      pool,
      &SiteUpsertForm::new("notification test".into(), instance.id),
    )
    .await?;
    let system_person = Person::create(
      pool,
      &PersonInsertForm::test_form(instance.id, &format!("system_{}", uuid::Uuid::new_v4())),
    )
    .await?;
    let local_site = LocalSite::create(
      pool,
      &LocalSiteInsertForm::new(site.id, system_person.id, domain.clone()),
    )
    .await?;
    LocalSiteRateLimit::create(pool, &LocalSiteRateLimitInsertForm::new(local_site.id)).await?;

    let timmy = create_local_user(pool, instance.id, local_site.id, "timmy_pcv").await?;

    let sara = create_local_user(pool, instance.id, local_site.id, "sara_pcv").await?;

    let remote_instance =
      Instance::read_or_create(pool, &format!("remote-{}.test", uuid::Uuid::new_v4())).await?;
    let jessica_form = PersonInsertForm::test_form(remote_instance.id, "jessica_mrv");
    let jessica = Person::create(pool, &jessica_form).await?;

    let community_form = CommunityInsertForm::new(
      instance.id,
      "test_community_pcv".to_string(),
      "pubkey".to_string(),
    );
    let community_form = CommunityInsertForm {
      origin_local_site_id: Some(local_site.id),
      ..community_form
    };
    let community = Community::create(pool, &community_form).await?;

    let timmy_post_form = PostInsertForm {
      origin_local_site_id: Some(local_site.id),
      ..PostInsertForm::new("timmy post prv".into(), timmy.person.id, community.id)
    };
    let timmy_post = Post::create(pool, &timmy_post_form).await?;

    let jessica_post_form = PostInsertForm {
      origin_local_site_id: Some(local_site.id),
      ..PostInsertForm::new("jessica post prv".into(), jessica.id, community.id)
    };
    let jessica_post = Post::create(pool, &jessica_post_form).await?;

    let timmy_comment_form = CommentInsertForm::new(
      timmy.person.id,
      timmy_post.id,
      community.id,
      "timmy comment prv".into(),
    );
    let timmy_comment_form = CommentInsertForm {
      origin_local_site_id: Some(local_site.id),
      ..timmy_comment_form
    };
    let timmy_comment = Comment::create(pool, &timmy_comment_form, None).await?;

    Ok(Data {
      instance,
      timmy,
      sara,
      jessica,
      community,
      timmy_post,
      jessica_post,
      timmy_comment,
      local_site_id: local_site.id,
      domain,
      remote_instance,
    })
  }

  async fn create_local_user(
    pool: &mut DbPool<'_>,
    instance_id: lemmy_db_schema_file::InstanceId,
    local_site_id: lemmy_db_schema_file::newtypes::LocalSiteId,
    name: &str,
  ) -> LemmyResult<LocalUserView> {
    let person = Person::create(
      pool,
      &PersonInsertForm {
        local: Some(true),
        origin_local_site_id: Some(local_site_id),
        ..PersonInsertForm::test_form(instance_id, name)
      },
    )
    .await?;
    let local_user = LocalUser::create(
      pool,
      &LocalUserInsertForm {
        local_site_id,
        ..LocalUserInsertForm::test_form(person.id)
      },
      vec![],
    )
    .await?;
    LocalUserView::read(pool, local_user.id).await
  }

  async fn insert_private_message(
    form: PrivateMessageInsertForm,
    context: &LemmyContext,
    local_site_id: lemmy_db_schema_file::newtypes::LocalSiteId,
  ) -> LemmyResult<()> {
    let pool = &mut context.pool();
    let pm = PrivateMessage::create(pool, &form).await?;
    let view = PrivateMessageView::read(pool, pm.id, None, local_site_id).await?;
    notify_private_message_internal(&view, false, context).await?;
    Ok(())
  }
  async fn setup_private_messages(data: &Data, context: &LemmyContext) -> LemmyResult<()> {
    let sara_timmy_message_form = PrivateMessageInsertForm::new(
      data.sara.person.id,
      data.timmy.person.id,
      "sara to timmy".into(),
    );
    insert_private_message(sara_timmy_message_form, context, data.local_site_id).await?;

    let sara_jessica_message_form = PrivateMessageInsertForm::new(
      data.sara.person.id,
      data.jessica.id,
      "sara to jessica".into(),
    );
    insert_private_message(sara_jessica_message_form, context, data.local_site_id).await?;

    let timmy_sara_message_form = PrivateMessageInsertForm::new(
      data.timmy.person.id,
      data.sara.person.id,
      "timmy to sara".into(),
    );
    insert_private_message(timmy_sara_message_form, context, data.local_site_id).await?;

    let jessica_timmy_message_form = PrivateMessageInsertForm::new(
      data.jessica.id,
      data.timmy.person.id,
      "jessica to timmy".into(),
    );
    insert_private_message(jessica_timmy_message_form, context, data.local_site_id).await?;

    Ok(())
  }

  async fn cleanup(data: Data, pool: &mut DbPool<'_>) -> LemmyResult<()> {
    Instance::delete(pool, data.instance.id).await?;
    Instance::delete(pool, data.remote_instance.id).await?;

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn replies() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = init_data(pool).await?;

    // Sara replied to timmys comment with a mention
    let sara_comment_form = CommentInsertForm::new(
      data.sara.person.id,
      data.timmy_post.id,
      data.community.id,
      format!("@timmy_notify@{}", data.domain).into(),
    );
    let sara_comment =
      Comment::create(pool, &sara_comment_form, Some(&data.timmy_comment.path)).await?;
    let notify_data = NotifyData {
      post: data.timmy_post.clone(),
      comment: Some(sara_comment.clone()),
      creator: data.sara.person.clone(),
      community: data.community.clone(),
      do_send_email: false,
      apub_mentions: None,
    };
    // Sent twice to make sure duplicate notifications are not created
    notify_data
      .clone()
      .send_internal(context.app_data().clone())
      .await?;
    notify_data
      .send_internal(context.app_data().clone())
      .await?;

    // Ensure that reply + mention only generates a single notification
    let timmy_unread_replies =
      NotificationView::get_unread_count(pool, &data.timmy.person, true).await?;
    assert_eq!(1, timmy_unread_replies);

    let timmy_inbox = NotificationQuery::default()
      .list(pool, &data.timmy.person)
      .await?;
    assert_length!(1, timmy_inbox);

    if let NotificationData::Comment(comment) = &timmy_inbox[0].data {
      assert_eq!(sara_comment.id, comment.comment.id);
      assert_eq!(data.timmy_post.id, comment.post.id);
      assert_eq!(data.sara.person.id, comment.creator.id);
      assert_eq!(
        data.timmy.person.id,
        timmy_inbox[0].notification.recipient_id
      );
      assert_eq!(NotificationType::Reply, timmy_inbox[0].notification.kind);
    } else {
      panic!("wrong type")
    };

    // Mark it as read
    Notification::mark_read_by_id_and_person(
      pool,
      timmy_inbox[0].notification.id,
      data.timmy.person.id,
      true,
    )
    .await?;

    let timmy_unread_replies =
      NotificationView::get_unread_count(pool, &data.timmy.person, true).await?;
    assert_eq!(0, timmy_unread_replies);

    let timmy_inbox_unread = NotificationQuery {
      unread_only: Some(true),
      ..Default::default()
    }
    .list(pool, &data.timmy.person)
    .await?;
    assert_length!(0, timmy_inbox_unread);

    // Make sure that marking as unread works
    Notification::mark_read_by_id_and_person(
      pool,
      timmy_inbox[0].notification.id,
      data.timmy.person.id,
      false,
    )
    .await?;

    let timmy_unread_replies =
      NotificationView::get_unread_count(pool, &data.timmy.person, true).await?;
    assert_eq!(1, timmy_unread_replies);

    let timmy_inbox_unread = NotificationQuery {
      unread_only: Some(true),
      ..Default::default()
    }
    .list(pool, &data.timmy.person)
    .await?;
    assert_length!(1, timmy_inbox_unread);

    cleanup(data, pool).await?;

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn reply_notification_checks_comment_author_block() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = init_data(pool).await?;

    // Sara blocks jessica, the author of the post
    let sara_blocks_jessica_form = PersonBlockForm::new(data.sara.person.id, data.jessica.id);
    PersonActions::block(pool, &sara_blocks_jessica_form).await?;

    // Sara comments on jessicas post, and timmy replies to sara
    let sara_comment_form = CommentInsertForm::new(
      data.sara.person.id,
      data.jessica_post.id,
      data.community.id,
      "sara comment".into(),
    );
    let sara_comment = Comment::create(pool, &sara_comment_form, None).await?;
    let timmy_reply_form = CommentInsertForm::new(
      data.timmy.person.id,
      data.jessica_post.id,
      data.community.id,
      "timmy reply".into(),
    );
    let timmy_reply = Comment::create(pool, &timmy_reply_form, Some(&sara_comment.path)).await?;
    NotifyData {
      post: data.jessica_post.clone(),
      comment: Some(timmy_reply.clone()),
      creator: data.timmy.person.clone(),
      community: data.community.clone(),
      do_send_email: false,
      apub_mentions: None,
    }
    .send_internal(context.app_data().clone())
    .await?;

    // Sara only blocked the post author, not timmy, so she must get the reply
    let sara_inbox = NotificationQuery::default()
      .list(pool, &data.sara.person)
      .await?;
    assert_length!(1, sara_inbox);
    if let NotificationData::Comment(comment) = &sara_inbox[0].data {
      assert_eq!(timmy_reply.id, comment.comment.id);
      assert_eq!(NotificationType::Reply, sara_inbox[0].notification.kind);
    } else {
      panic!("wrong type")
    };

    cleanup(data, pool).await?;

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn mentions() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = init_data(pool).await?;

    // Timmy mentions sara in a comment
    let timmy_mention_sara_form = NotificationInsertForm::new_comment(
      &data.timmy_comment,
      data.sara.person.id,
      NotificationType::Mention,
    );
    Notification::create(pool, &[timmy_mention_sara_form]).await?;

    // Jessica mentions sara in a post
    let jessica_mention_sara_form = NotificationInsertForm::new_post(
      &data.jessica_post,
      data.sara.person.id,
      NotificationType::Mention,
    );
    Notification::create(pool, &[jessica_mention_sara_form]).await?;

    // Test to make sure counts and blocks work correctly
    let sara_unread_mentions =
      NotificationView::get_unread_count(pool, &data.sara.person, true).await?;
    assert_eq!(2, sara_unread_mentions);

    let sara_inbox = NotificationQuery::default()
      .list(pool, &data.sara.person)
      .await?;
    assert_length!(2, sara_inbox);

    if let NotificationData::Post(post) = &sara_inbox[0].data {
      assert_eq!(data.jessica_post.id, post.post.id);
      assert_eq!(data.jessica.id, post.creator.id);
    } else {
      panic!("wrong type")
    }
    assert_eq!(data.sara.person.id, sara_inbox[0].notification.recipient_id);
    assert_eq!(NotificationType::Mention, sara_inbox[0].notification.kind);

    if let NotificationData::Comment(comment) = &sara_inbox[1].data {
      assert_eq!(data.timmy_comment.id, comment.comment.id);
      assert_eq!(data.timmy_post.id, comment.post.id);
      assert_eq!(data.timmy.person.id, comment.creator.id);
    } else {
      panic!("wrong type");
    }
    assert_eq!(data.sara.person.id, sara_inbox[1].notification.recipient_id);
    assert_eq!(NotificationType::Mention, sara_inbox[1].notification.kind);

    // Sara blocks timmy, and make sure these counts are now empty
    let sara_blocks_timmy_form = PersonBlockForm::new(data.sara.person.id, data.timmy.person.id);
    PersonActions::block(pool, &sara_blocks_timmy_form).await?;

    let sara_unread_mentions_after_block =
      NotificationView::get_unread_count(pool, &data.sara.person, true).await?;
    assert_eq!(1, sara_unread_mentions_after_block);

    let sara_inbox_after_block = NotificationQuery::default()
      .list(pool, &data.sara.person)
      .await?;
    assert_length!(1, sara_inbox_after_block);

    // Make sure the comment mention which timmy made is the hidden one
    assert_eq!(
      NotificationType::Mention,
      sara_inbox_after_block[0].notification.kind
    );

    // Unblock user so we can reuse the same person
    PersonActions::unblock(pool, &sara_blocks_timmy_form).await?;

    // Test the type filter
    let sara_inbox_mentions_only = NotificationQuery {
      type_: Some(NotificationTypeFilter::Mention),
      ..Default::default()
    }
    .list(pool, &data.sara.person)
    .await?;
    assert_length!(2, sara_inbox_mentions_only);

    assert_eq!(
      NotificationType::Mention,
      sara_inbox_mentions_only[0].notification.kind
    );

    // Turn Jessica into a bot account
    let person_update_form = PersonUpdateForm {
      bot_account: Some(true),
      ..Default::default()
    };
    Person::update(pool, data.jessica.id, &person_update_form).await?;

    // Make sure sara hides bot
    let sara_unread_mentions_after_hide_bots =
      NotificationView::get_unread_count(pool, &data.sara.person, false).await?;
    assert_eq!(1, sara_unread_mentions_after_hide_bots);

    let sara_inbox_after_hide_bots = NotificationQuery::default()
      .list(pool, &data.sara.person)
      .await?;
    assert_length!(1, sara_inbox_after_hide_bots);

    // Make sure the post mention which jessica made is the hidden one
    assert_eq!(
      NotificationType::Mention,
      sara_inbox_after_hide_bots[0].notification.kind
    );

    // Mark them all as read
    Notification::mark_all_as_read(pool, data.sara.person.id).await?;

    // Make sure none come back
    let sara_unread_mentions =
      NotificationView::get_unread_count(pool, &data.sara.person, true).await?;
    assert_eq!(0, sara_unread_mentions);

    let sara_inbox_unread = NotificationQuery {
      unread_only: Some(true),
      ..Default::default()
    }
    .list(pool, &data.sara.person)
    .await?;
    assert_length!(0, sara_inbox_unread);

    cleanup(data, pool).await?;

    Ok(())
  }

  /// Useful in combination with filter_map
  fn to_pm(x: NotificationView) -> Option<PrivateMessageView> {
    if let NotificationData::PrivateMessage(v) = x.data {
      Some(v)
    } else {
      None
    }
  }

  #[tokio::test]
  #[serial]
  async fn read_private_messages() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = init_data(pool).await?;
    setup_private_messages(&data, &context).await?;

    let timmy_messages: Vec<_> = NotificationQuery {
      type_: Some(NotificationTypeFilter::PrivateMessage),
      ..NotificationQuery::default()
    }
    .list(pool, &data.timmy.person)
    .await?
    .into_iter()
    .filter_map(to_pm)
    .collect();

    // The read even shows timmy's sent messages
    assert_length!(3, &timmy_messages);
    assert_eq!(timmy_messages[0].creator.id, data.jessica.id);
    assert_eq!(timmy_messages[0].recipient.id, data.timmy.person.id);
    assert_eq!(timmy_messages[1].creator.id, data.timmy.person.id);
    assert_eq!(timmy_messages[1].recipient.id, data.sara.person.id);
    assert_eq!(timmy_messages[2].creator.id, data.sara.person.id);
    assert_eq!(timmy_messages[2].recipient.id, data.timmy.person.id);

    let timmy_unread = NotificationView::get_unread_count(pool, &data.timmy.person, true).await?;
    assert_eq!(2, timmy_unread);

    let timmy_unread_messages: Vec<_> = NotificationQuery {
      unread_only: Some(true),
      ..Default::default()
    }
    .list(pool, &data.timmy.person)
    .await?
    .into_iter()
    .filter_map(to_pm)
    .collect();

    // The unread hides timmy's sent messages
    assert_length!(2, &timmy_unread_messages);
    assert_eq!(timmy_unread_messages[0].creator.id, data.jessica.id);
    assert_eq!(timmy_unread_messages[0].recipient.id, data.timmy.person.id);
    assert_eq!(timmy_unread_messages[1].creator.id, data.sara.person.id);
    assert_eq!(timmy_unread_messages[1].recipient.id, data.timmy.person.id);

    cleanup(data, pool).await?;

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn ensure_private_message_person_block() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = init_data(pool).await?;
    setup_private_messages(&data, &context).await?;

    // Make sure blocks are working
    let timmy_blocks_sara_form = PersonBlockForm::new(data.timmy.person.id, data.sara.person.id);

    let inserted_block = PersonActions::block(pool, &timmy_blocks_sara_form).await?;

    assert_eq!(
      (data.timmy.person.id, data.sara.person.id, true),
      (
        inserted_block.person_id,
        inserted_block.target_id,
        inserted_block.blocked_at.is_some()
      )
    );

    let timmy_messages: Vec<_> = NotificationQuery {
      unread_only: Some(true),
      ..Default::default()
    }
    .list(pool, &data.timmy.person)
    .await?
    .into_iter()
    .filter_map(to_pm)
    .collect();

    assert_length!(1, &timmy_messages);

    let timmy_unread = NotificationView::get_unread_count(pool, &data.timmy.person, true).await?;
    assert_eq!(1, timmy_unread);

    cleanup(data, pool).await?;

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn ensure_private_message_instance_block() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = init_data(pool).await?;
    setup_private_messages(&data, &context).await?;

    // Make sure instance_blocks are working
    let timmy_blocks_instance_form =
      InstancePersonsBlockForm::new(data.timmy.person.id, data.jessica.instance_id);

    let inserted_instance_block =
      InstanceActions::block_persons(pool, &timmy_blocks_instance_form).await?;

    assert_eq!(
      (data.timmy.person.id, data.jessica.instance_id, true),
      (
        inserted_instance_block.person_id,
        inserted_instance_block.instance_id,
        inserted_instance_block.blocked_persons_at.is_some()
      )
    );

    let timmy_messages: Vec<_> = NotificationQuery {
      unread_only: Some(true),
      ..Default::default()
    }
    .list(pool, &data.timmy.person)
    .await?
    .into_iter()
    .filter_map(to_pm)
    .collect();

    // Messages from Jessica are blocked, only messages from Sara are going through.
    assert_length!(1, &timmy_messages);
    assert_eq!(data.sara.person.id, timmy_messages[0].creator.id);

    let timmy_unread = NotificationView::get_unread_count(pool, &data.timmy.person, true).await?;
    assert_eq!(1, timmy_unread);

    cleanup(data, pool).await?;

    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn private_message_delete_by_recipient() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = init_data(pool).await?;
    setup_private_messages(&data, &context).await?;

    let timmy_messages: Vec<_> = NotificationQuery::default()
      .list(pool, &data.timmy.person)
      .await?
      .into_iter()
      .filter_map(to_pm)
      .collect();

    let timmy_recipient = timmy_messages
      .iter()
      .find(|x| x.recipient.id == data.timmy.person.id);
    let pm = timmy_recipient.map(|x| &x.private_message);

    // make sure the private message to timmy is found
    assert_ne!(pm, None);

    if let Some(pm) = pm {
      let view = PrivateMessageView::read(pool, pm.id, None, data.local_site_id).await?;
      let num_sender_messages_before = NotificationQuery::default()
        .list(pool, &view.creator)
        .await?
        .into_iter()
        .filter_map(to_pm)
        .count();

      let form = PrivateMessageUpdateForm {
        deleted_by_recipient: Some(true),
        ..Default::default()
      };

      let _pm = PrivateMessage::update(&mut context.pool(), pm.id, &form).await?;

      let timmy_messages_after: Vec<_> = NotificationQuery::default()
        .list(pool, &data.timmy.person)
        .await?
        .into_iter()
        .filter_map(to_pm)
        .collect();

      let pm_exists = timmy_messages_after
        .iter()
        .find(|x| x.private_message.id == pm.id);

      // the private message should no longer exist
      assert_eq!(pm_exists, None);

      let num_sender_messages_after = NotificationQuery::default()
        .list(pool, &view.creator)
        .await?
        .into_iter()
        .filter_map(to_pm)
        .count();

      // the sender should have the same # of messages
      assert_eq!(num_sender_messages_before, num_sender_messages_after);
    }

    cleanup(data, pool).await?;

    Ok(())
  }

  async fn create_private_notification_target(
    pool: &mut DbPool<'_>,
    data: &Data,
    name: &str,
  ) -> LemmyResult<(Community, Post)> {
    let community = Community::create(
      pool,
      &CommunityInsertForm {
        origin_local_site_id: Some(data.local_site_id),
        visibility: Some(CommunityVisibility::Private),
        ..CommunityInsertForm::new(data.instance.id, name.into(), "key".into())
      },
    )
    .await?;
    let post = Post::create(
      pool,
      &PostInsertForm {
        origin_local_site_id: Some(data.local_site_id),
        ..PostInsertForm::new(format!("{name} post"), data.timmy.person.id, community.id)
      },
    )
    .await?;
    Ok((community, post))
  }

  async fn unaccepted_private_notification_data<'a>(
    data: &'a Data,
    community: &'a Community,
    post: &'a Post,
  ) -> NotifyData {
    NotifyData {
      post: post.clone(),
      creator: data.timmy.person.clone(),
      community: community.clone(),
      comment: None,
      do_send_email: false,
      apub_mentions: None,
    }
  }

  async fn count_notifications_for(pool: &mut DbPool<'_>, person_id: PersonId) -> LemmyResult<i64> {
    let conn = &mut get_conn(pool).await?;
    Ok(
      notification::table
        .filter(notification::recipient_id.eq(person_id))
        .count()
        .get_result(conn)
        .await?,
    )
  }

  #[tokio::test]
  #[serial]
  async fn recipient_visibility_requires_membership_and_site_presence() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = init_data(pool).await?;
    let (private_community, private_post) =
      create_private_notification_target(pool, &data, "priv_visibility").await?;
    let notify = unaccepted_private_notification_data(&data, &private_community, &private_post).await;

    assert!(
      check_recipient_can_view(&data.sara, &notify, &context)
        .await
        .is_err()
    );

    CommunityActions::follow(
      pool,
      &CommunityFollowerForm::new(
        private_community.id,
        data.sara.person.id,
        CommunityFollowerState::ApprovalRequired,
      ),
    )
    .await?;
    CommunityActions::follow_accepted(pool, private_community.id, data.sara.person.id).await?;
    assert!(
      check_recipient_can_view(&data.sara, &notify, &context)
        .await
        .is_ok()
    );

    CommunityActions::unfollow(pool, data.sara.person.id, private_community.id).await?;
    assert!(
      check_recipient_can_view(&data.sara, &notify, &context)
        .await
        .is_err()
    );

    CommunityActions::follow(
      pool,
      &CommunityFollowerForm::new(
        private_community.id,
        data.sara.person.id,
        CommunityFollowerState::ApprovalRequired,
      ),
    )
    .await?;
    CommunityActions::follow_accepted(pool, private_community.id, data.sara.person.id).await?;
    let mut banned = data.sara.clone();
    banned.banned = true;
    assert!(
      check_recipient_can_view(&banned, &notify, &context)
        .await
        .is_err()
    );

    let second_domain = format!("notify-second-{}.test", uuid::Uuid::new_v4());
    let second_instance = Instance::read_or_create(pool, &second_domain).await?;
    let second_site = Site::create(
      pool,
      &SiteUpsertForm::new("second notify".into(), second_instance.id),
    )
    .await?;
    let second_system = Person::create(
      pool,
      &PersonInsertForm::test_form(second_instance.id, &format!("system_{}", uuid::Uuid::new_v4())),
    )
    .await?;
    let second_local_site = LocalSite::create(
      pool,
      &LocalSiteInsertForm::new(second_site.id, second_system.id, second_domain),
    )
    .await?;
    let second_community = Community::create(
      pool,
      &CommunityInsertForm {
        origin_local_site_id: Some(second_local_site.id),
        ..CommunityInsertForm::new(second_instance.id, "second_notify".into(), "key".into())
      },
    )
    .await?;
    let second_post = Post::create(
      pool,
      &PostInsertForm {
        origin_local_site_id: Some(second_local_site.id),
        ..PostInsertForm::new("second notify post".into(), second_system.id, second_community.id)
      },
    )
    .await?;
    let second_notify = NotifyData {
      post: second_post,
      creator: second_system,
      community: second_community,
      comment: None,
      do_send_email: false,
      apub_mentions: None,
    };
    assert!(
      check_recipient_can_view(&data.sara, &second_notify, &context)
        .await
        .is_err()
    );

    cleanup(data, pool).await?;
    Instance::delete(pool, second_instance.id).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn delivery_skips_recipients_without_current_access() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let pool = &mut context.pool();
    let data = init_data(pool).await?;
    let (private_community, private_post) =
      create_private_notification_target(pool, &data, "priv_delivery").await?;
    PostActions::update_notification_state(
      private_post.id,
      data.sara.person.id,
      PostNotificationsMode::AllComments,
      pool,
    )
    .await?;

    let blocked_comment = Comment::create(
      pool,
      &CommentInsertForm {
        origin_local_site_id: Some(data.local_site_id),
        ..CommentInsertForm::new(
          data.timmy.person.id,
          private_post.id,
          private_community.id,
          "blocked subscriber comment".into(),
        )
      },
      None,
    )
    .await?;
    NotifyData {
      post: private_post.clone(),
      creator: data.timmy.person.clone(),
      community: private_community.clone(),
      comment: Some(blocked_comment),
      do_send_email: false,
      apub_mentions: None,
    }
    .send_internal(context.app_data().clone())
    .await?;
    assert_eq!(0, count_notifications_for(pool, data.sara.person.id).await?);

    CommunityActions::follow(
      pool,
      &CommunityFollowerForm::new(
        private_community.id,
        data.sara.person.id,
        CommunityFollowerState::ApprovalRequired,
      ),
    )
    .await?;
    CommunityActions::follow_accepted(pool, private_community.id, data.sara.person.id).await?;
    let allowed_comment = Comment::create(
      pool,
      &CommentInsertForm {
        origin_local_site_id: Some(data.local_site_id),
        ..CommentInsertForm::new(
          data.timmy.person.id,
          private_post.id,
          private_community.id,
          "allowed subscriber comment".into(),
        )
      },
      None,
    )
    .await?;
    NotifyData {
      post: private_post.clone(),
      creator: data.timmy.person.clone(),
      community: private_community.clone(),
      comment: Some(allowed_comment),
      do_send_email: false,
      apub_mentions: None,
    }
    .send_internal(context.app_data().clone())
    .await?;
    assert_eq!(1, count_notifications_for(pool, data.sara.person.id).await?);

    let sara_parent = Comment::create(
      pool,
      &CommentInsertForm {
        origin_local_site_id: Some(data.local_site_id),
        ..CommentInsertForm::new(
          data.sara.person.id,
          private_post.id,
          private_community.id,
          "sara parent".into(),
        )
      },
      None,
    )
    .await?;
    CommunityActions::unfollow(pool, data.sara.person.id, private_community.id).await?;
    PostActions::update_notification_state(
      private_post.id,
      data.sara.person.id,
      PostNotificationsMode::RepliesAndMentions,
      pool,
    )
    .await?;

    let mention_comment = Comment::create(
      pool,
      &CommentInsertForm {
        origin_local_site_id: Some(data.local_site_id),
        ..CommentInsertForm::new(
          data.timmy.person.id,
          private_post.id,
          private_community.id,
          "private mention".into(),
        )
      },
      None,
    )
    .await?;
    NotifyData {
      post: private_post.clone(),
      creator: data.timmy.person.clone(),
      community: private_community.clone(),
      comment: Some(mention_comment),
      do_send_email: false,
      apub_mentions: Some(vec![data.sara.person.clone()]),
    }
    .send_internal(context.app_data().clone())
    .await?;
    assert_eq!(1, count_notifications_for(pool, data.sara.person.id).await?);

    let reply_comment = Comment::create(
      pool,
      &CommentInsertForm {
        origin_local_site_id: Some(data.local_site_id),
        ..CommentInsertForm::new(
          data.timmy.person.id,
          private_post.id,
          private_community.id,
          "private parent reply".into(),
        )
      },
      Some(&sara_parent.path),
    )
    .await?;
    NotifyData {
      post: private_post,
      creator: data.timmy.person.clone(),
      community: private_community,
      comment: Some(reply_comment),
      do_send_email: false,
      apub_mentions: None,
    }
    .send_internal(context.app_data().clone())
    .await?;
    assert_eq!(1, count_notifications_for(pool, data.sara.person.id).await?);

    cleanup(data, pool).await?;
    Ok(())
  }
}
