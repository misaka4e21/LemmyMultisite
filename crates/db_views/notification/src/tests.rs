use crate::{NotificationData, NotificationView, impls::NotificationQuery};
use diesel::QueryDsl;
use diesel_async::RunQueryDsl;
use lemmy_db_schema::{
  NotificationTypeFilter, assert_length,
  impls::presence::{ensure_community_site, ensure_post_site, ensure_comment_site},
  source::{
    comment::{Comment, CommentInsertForm},
      community::{Community, CommunityInsertForm, CommunityUpdateForm},
    instance::Instance,
    modlog::{Modlog, ModlogInsertForm},
    notification::{Notification, NotificationInsertForm},
    person::{Person, PersonInsertForm},
    post::{Post, PostInsertForm},
    private_message::{PrivateMessage, PrivateMessageInsertForm},
  },
};
  use lemmy_db_schema_file::{
    enums::NotificationType,
    schema::{comment_site, community_site, post_site},
  };
use lemmy_diesel_utils::{
    connection::{DbPool, build_db_pool_for_tests, get_conn},
  traits::Crud,
};
use lemmy_utils::error::LemmyResult;
use pretty_assertions::assert_eq;
use serial_test::serial;

struct Data {
  alice: Person,
  bob: Person,
  carmen: Person,
}

async fn init_data(pool: &mut DbPool<'_>) -> LemmyResult<Data> {
  let instance = Instance::read_or_create(pool, "my_domain.tld").await?;

  let alice_form = PersonInsertForm::test_form(instance.id, "alice2");
  let alice = Person::create(pool, &alice_form).await?;

  let bob_form = PersonInsertForm::test_form(instance.id, "bob2");
  let bob = Person::create(pool, &bob_form).await?;

  let carmen_form = PersonInsertForm::test_form(instance.id, "carmen2");
  let carmen = Person::create(pool, &carmen_form).await?;

  Ok(Data { alice, bob, carmen })
}

async fn cleanup(data: Data, pool: &mut DbPool<'_>) -> LemmyResult<()> {
  Instance::delete(pool, data.bob.instance_id).await?;
  Ok(())
}

#[tokio::test]
#[serial]
async fn test_private_message() -> LemmyResult<()> {
  let pool = &build_db_pool_for_tests();
  let pool = &mut pool.into();
  let data = init_data(pool).await?;

  let count = NotificationView::get_unread_count(pool, &data.alice, false).await?;
  assert_eq!(0, count);
  let notifs = NotificationQuery::default().list(pool, &data.alice).await?;
  assert_length!(0, notifs);

  let form = &PrivateMessageInsertForm::new(
    data.bob.id,
    data.alice.id,
    "bob to alice message".to_string(),
  );
  let pm = PrivateMessage::create(pool, form).await?;
  let form = NotificationInsertForm::new_private_message(&pm);
  // Created twice to make sure duplicate notifications are not created
  Notification::create(pool, std::slice::from_ref(&form)).await?;
  Notification::create(pool, &[form]).await?;

  let form = &PrivateMessageInsertForm::new(
    data.carmen.id,
    data.alice.id,
    "carmen to alice message".to_string(),
  );
  let pm = PrivateMessage::create(pool, form).await?;
  let form = NotificationInsertForm::new_private_message(&pm);
  Notification::create(pool, &[form]).await?;

  let count = NotificationView::get_unread_count(pool, &data.alice, false).await?;
  assert_eq!(2, count);
  let notifs = NotificationQuery::default().list(pool, &data.alice).await?;
  assert_length!(2, notifs);
  assert_eq!(Some(pm.id), notifs[0].notification.private_message_id);
  assert_eq!(pm.recipient_id, notifs[0].notification.recipient_id);
  assert!(!notifs[0].notification.read);
  let NotificationData::PrivateMessage(notif_pm) = &notifs[0].data else {
    panic!();
  };
  assert_eq!(pm, notif_pm.private_message);
  assert!(
    NotificationView::read(pool, notifs[0].notification.id, &data.bob)
      .await
      .is_err()
  );

  // Make sure filtering is working correctly, filter for bobs messages
  let notifs = NotificationQuery {
    creator_id: Some(data.bob.id),
    ..NotificationQuery::default()
  }
  .list(pool, &data.alice)
  .await?;
  assert_length!(1, notifs);

  // Now create a message from alice to bob
  let form = &PrivateMessageInsertForm::new(
    data.alice.id,
    data.bob.id,
    "alice to bob message".to_string(),
  );
  let pm = PrivateMessage::create(pool, form).await?;
  let form = NotificationInsertForm::new_private_message(&pm);
  Notification::create(pool, &[form]).await?;

  // The unread count should still be 2.
  let count = NotificationView::get_unread_count(pool, &data.alice, false).await?;
  assert_eq!(2, count);

  // The simple notifs should still be 2.
  let notifs = NotificationQuery::default().list(pool, &data.alice).await?;
  assert_length!(2, notifs);

  // The filtered notifs should still be 1.
  let notifs = NotificationQuery {
    creator_id: Some(data.bob.id),
    ..NotificationQuery::default()
  }
  .list(pool, &data.alice)
  .await?;
  assert_length!(1, notifs);

  // But when filtering by the private message type, it should include your own messages also
  let notifs = NotificationQuery {
    type_: Some(NotificationTypeFilter::PrivateMessage),
    ..NotificationQuery::default()
  }
  .list(pool, &data.alice)
  .await?;
  assert_length!(3, notifs);

  // Bob filter should be only the messages between you and bob
  let notifs = NotificationQuery {
    creator_id: Some(data.bob.id),
    type_: Some(NotificationTypeFilter::PrivateMessage),
    ..NotificationQuery::default()
  }
  .list(pool, &data.alice)
  .await?;
  assert_length!(2, notifs);

  cleanup(data, pool).await
}

#[tokio::test]
#[serial]
async fn notification_targets_require_current_site_presence() -> LemmyResult<()> {
  use lemmy_db_schema::test_data::TestData;

  let pool = &build_db_pool_for_tests();
  let pool = &mut pool.into();
  let data = TestData::create(pool).await?;
  let community = Community::create(
    pool,
    &CommunityInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..CommunityInsertForm::new(
        data.instance.id,
        "notif_presence".into(),
        "key".into(),
      )
    },
  )
  .await?;
  let post = Post::create(
    pool,
    &PostInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..PostInsertForm::new("notification presence post".into(), data.person.id, community.id)
    },
  )
  .await?;
  let comment = Comment::create(
    pool,
    &CommentInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..CommentInsertForm::new(
        data.person.id,
        post.id,
        community.id,
        "notification presence comment".into(),
      )
    },
    None,
  )
  .await?;
  let notifications = Notification::create(
    pool,
    &[
      NotificationInsertForm::new_post(&post, data.person.id, NotificationType::Subscribed),
      NotificationInsertForm::new_comment(&comment, data.person.id, NotificationType::Reply),
    ],
  )
  .await?;
  assert_eq!(2, notifications.len());
  assert_eq!(2, NotificationView::get_unread_count(pool, &data.person, false).await?);
  assert_length!(2, NotificationQuery::default().list(pool, &data.person).await?);
  assert!(
    NotificationView::read(pool, notifications[0].id, &data.person)
      .await
      .is_ok()
  );

  {
    let conn = &mut get_conn(pool).await?;
    diesel::delete(community_site::table.find((data.local_site.id, community.id)))
      .execute(conn)
      .await?;
  }
  assert_eq!(0, NotificationView::get_unread_count(pool, &data.person, false).await?);
  assert_length!(0, NotificationQuery::default().list(pool, &data.person).await?);
  assert!(
    NotificationView::read(pool, notifications[0].id, &data.person)
      .await
      .is_err()
  );
  ensure_community_site(pool, data.local_site.id, community.id).await?;

  {
    let conn = &mut get_conn(pool).await?;
    diesel::delete(post_site::table.find((data.local_site.id, post.id)))
      .execute(conn)
      .await?;
  }
  assert_eq!(0, NotificationView::get_unread_count(pool, &data.person, false).await?);
  ensure_post_site(pool, data.local_site.id, post.id).await?;

  {
    let conn = &mut get_conn(pool).await?;
    diesel::delete(comment_site::table.find((data.local_site.id, comment.id)))
      .execute(conn)
      .await?;
  }
  assert_eq!(1, NotificationView::get_unread_count(pool, &data.person, false).await?);
  let remaining = NotificationQuery::default().list(pool, &data.person).await?;
  assert_eq!(
    Some(post.id),
    remaining
      .items
      .iter()
      .next()
      .and_then(|n| n.notification.post_id)
  );
  ensure_comment_site(pool, data.local_site.id, comment.id).await?;

  Community::update(
    pool,
    community.id,
    &CommunityUpdateForm {
      removed: Some(true),
      ..Default::default()
    },
  )
  .await?;
  assert_eq!(0, NotificationView::get_unread_count(pool, &data.person, false).await?);

  data.delete(pool).await
}

#[tokio::test]
#[serial]
async fn site_removed_private_message_is_hidden_from_notifications() -> LemmyResult<()> {
  use lemmy_db_schema::{
    impls::presence::{
      ensure_comment_site, ensure_local_person_site, ensure_post_site, ensure_private_message_site,
      set_creator_content_site_removed,
    },
    test_data::TestData,
  };

  let pool = &build_db_pool_for_tests();
  let pool = &mut pool.into();
  let data = TestData::create(pool).await?;
  ensure_local_person_site(pool, data.local_site.id, data.person.id).await?;
  let recipient = Person::read(pool, data.person.id).await?;
  let sender = Person::create(
    pool,
    &PersonInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..PersonInsertForm::test_form(data.instance.id, "notification_sender")
    },
  )
  .await?;
  let message = PrivateMessage::create(
    pool,
    &PrivateMessageInsertForm::new(sender.id, recipient.id, "message".into()),
  )
  .await?;
  let community = Community::create(
    pool,
    &CommunityInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..CommunityInsertForm::new(data.instance.id, "notifications".into(), "key".into())
    },
  )
  .await?;
  let post = Post::create(
    pool,
    &PostInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..PostInsertForm::new("post".into(), sender.id, community.id)
    },
  )
  .await?;
  let other_post = Post::create(
    pool,
    &PostInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..PostInsertForm::new("other".into(), recipient.id, community.id)
    },
  )
  .await?;
  let comment = Comment::create(
    pool,
    &CommentInsertForm {
      origin_local_site_id: Some(data.local_site.id),
      ..CommentInsertForm::new(sender.id, other_post.id, community.id, "comment".into())
    },
    None,
  )
  .await?;
  ensure_private_message_site(pool, data.local_site.id, message.id, "both").await?;
  ensure_post_site(pool, data.local_site.id, post.id).await?;
  ensure_post_site(pool, data.local_site.id, other_post.id).await?;
  ensure_comment_site(pool, data.local_site.id, comment.id).await?;
  let notifications = Notification::create(
    pool,
    &[
      NotificationInsertForm::new_private_message(&message),
      NotificationInsertForm::new_post(&post, recipient.id, NotificationType::Subscribed),
      NotificationInsertForm::new_comment(&comment, recipient.id, NotificationType::Reply),
    ],
  )
  .await?;
  let notification_id = notifications[0].id;
  assert_eq!(
    NotificationView::get_unread_count(pool, &recipient, false).await?,
    3
  );
  assert!(
    NotificationView::read(pool, notification_id, &recipient)
      .await
      .is_ok()
  );
  set_creator_content_site_removed(pool, data.local_site.id, sender.id, true).await?;
  assert_eq!(
    NotificationView::get_unread_count(pool, &recipient, false).await?,
    0
  );
  assert_length!(
    0,
    NotificationQuery::default().list(pool, &recipient).await?
  );
  assert!(
    NotificationView::read(pool, notification_id, &recipient)
      .await
      .is_err()
  );
  set_creator_content_site_removed(pool, data.local_site.id, sender.id, false).await?;
  assert_eq!(
    NotificationView::get_unread_count(pool, &recipient, false).await?,
    3
  );
  data.delete(pool).await
}

#[tokio::test]
#[serial]
async fn test_post() -> LemmyResult<()> {
  let pool = &build_db_pool_for_tests();
  let pool = &mut pool.into();
  let data = init_data(pool).await?;

  let count = NotificationView::get_unread_count(pool, &data.alice, false).await?;
  assert_eq!(0, count);
  let notifs = NotificationQuery::default().list(pool, &data.alice).await?;
  assert_length!(0, notifs);

  let community_form = CommunityInsertForm::new(
    data.alice.instance_id,
    "comm".to_string(),
    "pubkey".to_string(),
  );
  let community = Community::create(pool, &community_form).await?;

  let post_form = PostInsertForm::new("title".to_string(), data.bob.id, community.id);
  let post = Post::create(pool, &post_form).await?;

  let notif_form =
    NotificationInsertForm::new_post(&post, data.alice.id, NotificationType::Subscribed);
  // Created twice to make sure duplicate notifications are not created
  Notification::create(pool, std::slice::from_ref(&notif_form)).await?;
  Notification::create(pool, &[notif_form]).await?;

  let count = NotificationView::get_unread_count(pool, &data.alice, false).await?;
  assert_eq!(1, count);
  let notifs1 = NotificationQuery::default().list(pool, &data.alice).await?;
  assert_length!(1, notifs1);
  assert_eq!(Some(post.id), notifs1[0].notification.post_id);
  assert!(!notifs1[0].notification.read);
  let NotificationData::Post(notif_post) = &notifs1[0].data else {
    panic!();
  };
  assert_eq!(post, notif_post.post);
  Notification::mark_read_by_id_and_person(pool, notifs1[0].notification.id, data.alice.id, true)
    .await?;
  let count = NotificationView::get_unread_count(pool, &data.alice, false).await?;
  assert_eq!(0, count);

  // create a notification entry for removed post
  let mod_remove_post_form =
    ModlogInsertForm::mod_remove_post(data.bob.id, &post, true, "reason", None);
  let mod_remove_post = &Modlog::create(pool, &[mod_remove_post_form]).await?[0];
  let notif_form = NotificationInsertForm::new_mod_action(mod_remove_post, data.alice.id);
  Notification::create(pool, &[notif_form]).await?;

  let count = NotificationView::get_unread_count(pool, &data.alice, false).await?;
  assert_eq!(1, count);
  let notifs2 = NotificationQuery {
    unread_only: Some(true),
    ..Default::default()
  }
  .list(pool, &data.alice)
  .await?;
  assert_length!(1, notifs2);
  assert_eq!(Some(mod_remove_post.id), notifs2[0].notification.modlog_id);
  assert!(!notifs2[0].notification.read);
  let NotificationData::ModAction(notif_remove_post) = &notifs2[0].data else {
    panic!();
  };
  assert_eq!(mod_remove_post, &notif_remove_post.modlog);

  Notification::delete(pool, notifs1[0].notification.id).await?;
  Notification::delete(pool, notifs2[0].notification.id).await?;
  cleanup(data, pool).await
}

#[tokio::test]
#[serial]
async fn test_modlog() -> LemmyResult<()> {
  let pool = &build_db_pool_for_tests();
  let pool = &mut pool.into();
  let data = init_data(pool).await?;

  // create a community and post
  let form = CommunityInsertForm::new(data.alice.instance_id, "test".to_string(), String::new());
  let community = Community::create(pool, &form).await?;

  let form = PostInsertForm {
    ..PostInsertForm::new("123".to_string(), data.bob.id, community.id)
  };
  let post = Post::create(pool, &form).await?;

  let form = CommentInsertForm {
    removed: Some(true),
    ..CommentInsertForm::new(data.bob.id, post.id, community.id, String::new())
  };
  let comment = Comment::create(pool, &form, None).await?;

  // remove the comment and check notifs
  let form = ModlogInsertForm::mod_remove_comment(
    data.alice.id,
    &comment,
    community.id,
    true,
    "rule 1",
    None,
  );
  let modlog = &Modlog::create(pool, &[form]).await?[0];

  let form = NotificationInsertForm::new_mod_action(modlog, data.bob.id);
  // Created twice to make sure duplicate notifications are not created
  let notification = &Notification::create(pool, std::slice::from_ref(&form)).await?[0];
  Notification::create(pool, &[form]).await?;

  let count = NotificationView::get_unread_count(pool, &data.bob, false).await?;
  assert_eq!(1, count);
  let notifs = NotificationQuery::default().list(pool, &data.bob).await?;
  assert_length!(1, notifs);
  let NotificationData::ModAction(m) = &notifs[0].data else {
    panic!();
  };
  assert_eq!(notification, &notifs[0].notification);
  assert_eq!(modlog, &m.modlog);
  assert_eq!(Some(data.alice.id), m.moderator.as_ref().map(|m| m.id));
  assert_eq!(Some(data.bob.id), m.target_person.as_ref().map(|p| p.id));
  assert_eq!(Some(comment.id), m.target_comment.as_ref().map(|c| c.id));

  cleanup(data, pool).await
}
