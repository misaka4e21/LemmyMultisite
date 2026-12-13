use crate::context::LemmyContext;
use activitypub_federation::config::Data;
use either::Either;
use lemmy_db_schema::source::{
  comment::Comment, community::Community, multi_community::MultiCommunity, person::Person,
  post::Post, private_message::PrivateMessage, site::Site,
};
use lemmy_db_schema_file::{
  PersonId,
  newtypes::{CommunityId, ReportCombinedId},
};
use lemmy_db_views_comment::CommentView;
use lemmy_db_views_community::api::BanFromCommunity;
use lemmy_db_views_post::PostView;
use lemmy_db_views_private_message::PrivateMessageView;
use lemmy_diesel_utils::dburl::DbUrl;
use lemmy_utils::error::LemmyResult;
use std::sync::LazyLock;
use tokio::{
  sync::{
    Mutex, mpsc,
    mpsc::{UnboundedReceiver, UnboundedSender, WeakUnboundedSender},
  },
  task::JoinHandle,
};
use url::Url;

#[derive(Debug)]
pub enum SendActivityData {
  CreatePost(Post),
  UpdatePost(Post),
  DeletePost(Post, Person, Community),
  RemovePost {
    post: Post,
    moderator: Person,
    reason: String,
    removed: bool,
    with_replies: bool,
  },
  LockPost(Post, Person, bool, String),
  FeaturePost(Post, Person, bool),
  CreateComment(Comment),
  UpdateComment(Comment),
  DeleteComment(Comment, Person, Community),
  RemoveComment {
    comment: Comment,
    moderator: Person,
    community: Community,
    reason: String,
    with_replies: bool,
  },
  LockComment(Comment, Person, bool, String),
  LikePostOrComment {
    object_id: DbUrl,
    actor: Person,
    community: Community,
    previous_is_upvote: Option<bool>,
    new_is_upvote: Option<bool>,
  },
  FollowCommunity(Community, Person, bool),
  NotifyCommunityMods(Community, Person, bool),
  FollowMultiCommunity(MultiCommunity, Person, bool),
  PrivateCommunityAcceptFollower {
    moderator: Person,
    community_id: CommunityId,
    person_id: PersonId,
    follow_activity_id: Option<DbUrl>,
  },
  PrivateCommunityRejectFollower {
    moderator: Person,
    community_id: CommunityId,
    person_id: PersonId,
    follow_activity_id: Option<DbUrl>,
  },
  UpdateCommunity(Person, Community),
  DeleteCommunity(Person, Community, bool),
  CommunityFederationTransition(Person, Community, bool),
  RemoveCommunity {
    moderator: Person,
    community: Community,
    reason: String,
    removed: bool,
  },
  AddModToCommunity {
    moderator: Person,
    community_id: CommunityId,
    target: PersonId,
    added: bool,
  },
  BanFromCommunity {
    moderator: Person,
    community_id: CommunityId,
    target: Person,
    data: BanFromCommunity,
  },
  BanFromSite {
    moderator: Person,
    banned_user: Person,
    reason: String,
    remove_or_restore_data: Option<bool>,
    ban: bool,
    expires_at: Option<i64>,
  },
  CreatePrivateMessage(PrivateMessageView),
  UpdatePrivateMessage(PrivateMessageView),
  DeletePrivateMessage(Person, PrivateMessage, bool),
  DeleteUser(Person, bool),
  CreateReport {
    object_id: Url,
    report_id: ReportCombinedId,
    actor: Person,
    receiver: Either<Site, Community>,
    reason: String,
  },
  SendResolveReport {
    object_id: Url,
    actor: Person,
    report_creator: Person,
    receiver: Either<Site, Community>,
  },
  UpdateMultiCommunity(MultiCommunity, Person),
  Warning(Box<Either<PostView, CommentView>>, String, Person),
}

// TODO: instead of static, move this into LemmyContext. make sure that stopping the process with
//       ctrl+c still works.
static ACTIVITY_CHANNEL: LazyLock<ActivityChannel> = LazyLock::new(|| {
  let (sender, receiver) = mpsc::unbounded_channel();
  let weak_sender = sender.downgrade();
  ActivityChannel {
    weak_sender,
    receiver: Mutex::new(receiver),
    keepalive_sender: Mutex::new(Some(sender)),
  }
});

pub struct ActivityChannel {
  weak_sender: WeakUnboundedSender<(SendActivityData, Data<LemmyContext>)>,
  receiver: Mutex<UnboundedReceiver<(SendActivityData, Data<LemmyContext>)>>,
  keepalive_sender: Mutex<Option<UnboundedSender<(SendActivityData, Data<LemmyContext>)>>>,
}

impl ActivityChannel {
  pub async fn retrieve_activity() -> Option<(SendActivityData, Data<LemmyContext>)> {
    let mut lock = ACTIVITY_CHANNEL.receiver.lock().await;
    lock.recv().await
  }

  pub fn submit_activity(data: SendActivityData, context: &Data<LemmyContext>) -> LemmyResult<()> {
    // could do `ACTIVITY_CHANNEL.keepalive_sender.lock()` instead and get rid of weak_sender,
    // not sure which way is more efficient
    if let Some(sender) = ACTIVITY_CHANNEL.weak_sender.upgrade() {
      sender.send((data, context.reset_request_count()))?;
    }
    Ok(())
  }

  pub async fn close(outgoing_activities_task: JoinHandle<()>) -> LemmyResult<()> {
    ACTIVITY_CHANNEL.keepalive_sender.lock().await.take();
    outgoing_activities_task.await?;
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::{ActivityChannel, SendActivityData};
  use crate::context::LemmyContext;
  use activitypub_federation::config::FederationConfig;
  use lemmy_db_schema::test_data::TestData;
  use lemmy_db_schema_file::{PersonId, newtypes::CommunityId};
  use lemmy_utils::error::LemmyResult;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn outgoing_queue_keeps_request_context() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let test_data = TestData::create(&mut base.pool()).await?;
    let first = FederationConfig::builder()
      .domain("first.example")
      .app_data(base.app_data().clone())
      .debug(true)
      .http_fetch_limit(0)
      .build()
      .await?
      .to_request_data();
    let second = FederationConfig::builder()
      .domain("second.example")
      .app_data(base.app_data().clone())
      .debug(true)
      .http_fetch_limit(0)
      .build()
      .await?
      .to_request_data();
    for context in [&first, &second] {
      ActivityChannel::submit_activity(
        SendActivityData::PrivateCommunityAcceptFollower {
          moderator: test_data.person.clone(),
          community_id: CommunityId(1),
          person_id: PersonId(1),
          follow_activity_id: None,
        },
        context,
      )?;
    }
    let (_, first_received) = ActivityChannel::retrieve_activity().await.unwrap();
    let (_, second_received) = ActivityChannel::retrieve_activity().await.unwrap();
    assert_eq!(first_received.domain(), "first.example");
    assert_eq!(second_received.domain(), "second.example");
    test_data.delete(&mut base.pool()).await?;
    Ok(())
  }
}
