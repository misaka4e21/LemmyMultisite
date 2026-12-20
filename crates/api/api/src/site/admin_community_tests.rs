use super::{
  admin_ban_community::admin_ban_community, admin_list_communities::admin_list_communities,
  oauth_tenant_tests::site_context,
};
use crate::{
  comment::like::like_comment,
  community::{
    follow::follow_community, transfer::transfer_community,
    update_notifications::edit_community_notifications,
  },
  federation::list_person_content::list_person_content,
  post::{
    feature::feature_post, like::like_post, update_notifications::edit_post_notifications,
  },
  reports::community_report::create::create_community_report,
};
use actix_web::web::{Json, Query};
use chrono::Utc;
use diesel::{ExpressionMethods, QueryDsl};
use diesel_async::RunQueryDsl;
use lemmy_api_crud::{
  comment::create::create_comment,
  community::{delete::delete_community, remove::remove_community, update::edit_community},
  multi_community::{
    create_entry::create_multi_community_entry, delete_entry::delete_multi_community_entry,
    update::edit_multi_community,
  },
  post::create::create_post,
};
use lemmy_api_utils::{
  context::LemmyContext, send_activity::ActivityChannel, utils::check_community_user_action,
};
use lemmy_db_schema::{
  PostFeatureType,
  impls::presence::{
    ensure_comment_site, ensure_community_site, ensure_multi_community_site, ensure_post_site,
    set_post_site_removed,
  },
  source::{
    comment::{Comment, CommentActions, CommentInsertForm},
    community::{
      Community, CommunityActions, CommunityFollowerForm, CommunityInsertForm,
      CommunityModeratorForm,
    },
    community_ban::{CommunityBan, CommunityBanForm},
    instance::Instance,
    local_site::{LocalSite, LocalSiteInsertForm},
    local_site_rate_limit::{LocalSiteRateLimit, LocalSiteRateLimitInsertForm},
    local_user::{LocalUser, LocalUserInsertForm},
    multi_community::{MultiCommunity, MultiCommunityEntry, MultiCommunityInsertForm},
    notification::{Notification, NotificationInsertForm},
    person::{Person, PersonInsertForm},
    post::{
      Post, PostActions, PostHideForm, PostInsertForm, PostLikeForm, PostSavedForm,
      PostUpdateForm,
    },
    site::{Site, SiteUpsertForm},
  },
  test_data::TestData,
  traits::{Followable, Likeable, Saveable},
};
use lemmy_db_schema_file::{
  InstanceId, PersonId,
  enums::{
    CommunityFollowerState, CommunityNotificationsMode, CommunityVisibility, ListingType,
    ModlogKind, NotificationType, PostNotificationsMode,
  },
  schema::{comment, community_report, community_site, modlog, post, post_site},
};
use lemmy_db_views_comment::{
  CommentView,
  api::{CreateComment, CreateCommentLike},
  impls::CommentQuery,
};
use lemmy_db_views_community::{
  CommunityView,
  api::{
    AdminBanCommunity, AdminCommunityScope, AdminListCommunities,
    CreateOrDeleteMultiCommunityEntry, DeleteCommunity, EditCommunity,
    EditCommunityNotifications, EditMultiCommunity, FollowCommunity, RemoveCommunity,
    TransferCommunity,
  },
  impls::CommunityQuery,
};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_notification::{NotificationView, impls::NotificationQuery};
use lemmy_db_views_person_content_combined::{
  ListPersonContent, impls::PersonContentCombinedQuery,
};
use lemmy_db_views_person_liked_combined::impls::PersonLikedCombinedQuery;
use lemmy_db_views_person_saved_combined::impls::PersonSavedCombinedQuery;
use lemmy_db_views_post::{
  PostView,
  api::{CreatePost, CreatePostLike, EditPostNotifications, FeaturePost},
  impls::PostQuery,
};
use lemmy_db_views_report_combined::api::CreateCommunityReport;
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  traits::Crud,
};
use lemmy_utils::error::LemmyResult;
use serial_test::serial;
use std::time::Duration;
use url::Url;

fn unique_suffix() -> i64 {
  Utc::now().timestamp_nanos_opt().unwrap_or_default()
}

async fn create_admin(pool: &mut DbPool<'_>, data: &TestData) -> LemmyResult<LocalUserView> {
  LocalUser::create(
    pool,
    &LocalUserInsertForm {
      local_site_id: data.local_site.id,
      ..LocalUserInsertForm::test_form_admin(data.person.id)
    },
    vec![],
  )
  .await?;
  LocalUserView::read_person(pool, data.person.id).await
}

async fn create_extra_site(
  pool: &mut DbPool<'_>,
  prefix: &str,
) -> LemmyResult<(Instance, Site, LocalSite)> {
  let unique = unique_suffix();
  let domain = format!("{prefix}-{unique}.example");
  let instance = Instance::read_or_create(pool, &domain).await?;
  let site = Site::create(pool, &SiteUpsertForm::new(prefix.into(), instance.id)).await?;
  let system = Person::create(
    pool,
    &PersonInsertForm::test_form(instance.id, &format!("{prefix}_system_{unique}")),
  )
  .await?;
  let local_site =
    LocalSite::create(pool, &LocalSiteInsertForm::new(site.id, system.id, domain)).await?;
  LocalSiteRateLimit::create(pool, &LocalSiteRateLimitInsertForm::new(local_site.id)).await?;
  Ok((instance, site, local_site))
}

async fn create_owned_community(
  pool: &mut DbPool<'_>,
  instance_id: lemmy_db_schema_file::InstanceId,
  origin: lemmy_db_schema_file::newtypes::LocalSiteId,
  name: String,
) -> LemmyResult<Community> {
  Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(true),
      origin_local_site_id: Some(origin),
      ..CommunityInsertForm::new(instance_id, name, "key".into())
    },
  )
  .await
}

async fn create_site_post(
  pool: &mut DbPool<'_>,
  author_id: PersonId,
  local_site_id: lemmy_db_schema_file::newtypes::LocalSiteId,
  community_id: lemmy_db_schema_file::newtypes::CommunityId,
  title: &str,
) -> LemmyResult<Post> {
  Post::create(
    pool,
    &PostInsertForm {
      local: Some(true),
      origin_local_site_id: Some(local_site_id),
      ..PostInsertForm::new(title.to_string(), author_id, community_id)
    },
  )
  .await
}

async fn drain_activity_queue() {
  while tokio::time::timeout(
    Duration::from_millis(5),
    ActivityChannel::retrieve_activity(),
  )
  .await
  .is_ok()
  {}
}

async fn assert_no_queued_activity(site_ids: &[lemmy_db_schema_file::newtypes::LocalSiteId]) {
  while let Ok(Some((_, context))) =
    tokio::time::timeout(Duration::from_millis(20), ActivityChannel::retrieve_activity()).await
  {
    if let Some(queued_site) = context.tenant().map(|tenant| tenant.local_site().id) {
      assert!(
        !site_ids.contains(&queued_site),
        "unexpected queued activity for local site {queued_site:?}"
      );
    }
  }
}

#[tokio::test]
#[serial]
async fn admin_community_listing_includes_owned_and_banned_communities() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let admin = create_admin(pool, &first).await?;
  let (first_context, first_tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(first_context.app_data().clone());
  let unique = unique_suffix();
  let suffix = (unique % 1_000_000) as u32;

  let hidden = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(true),
      origin_local_site_id: Some(first.local_site.id),
      directory_visible: Some(false),
      deleted: Some(true),
      ..CommunityInsertForm::new(first.instance.id, format!("hid{suffix}"), "key".into())
    },
  )
  .await?;

  let (second_instance, _, second_local_site) = create_extra_site(pool, "admin-list-other").await?;
  let other_local = create_owned_community(
    pool,
    second_instance.id,
    second_local_site.id,
    format!("othl{suffix}"),
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, other_local.id).await?;

  let (remote_instance, _, _) = create_extra_site(pool, "admin-list-remote").await?;
  let remote = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(false),
      ..CommunityInsertForm::new(remote_instance.id, format!("rem{suffix}"), "key".into())
    },
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, remote.id).await?;
  CommunityBan::ban(pool, &CommunityBanForm::new(first.local_site.id, remote.id)).await?;

  let local_page = admin_list_communities(
    Query(AdminListCommunities::default()),
    web_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?
  .0;
  assert!(local_page.items.iter().any(|c| c.community.id == hidden.id));
  assert!(
    !local_page
      .items
      .iter()
      .any(|c| c.community.id == other_local.id)
  );
  assert!(!local_page.items.iter().any(|c| c.community.id == remote.id));

  let banned_page = admin_list_communities(
    Query(AdminListCommunities {
      view: Some(AdminCommunityScope::Banned),
      ..Default::default()
    }),
    web_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?
  .0;
  let banned = banned_page
    .items
    .iter()
    .find(|c| c.community.id == remote.id);
  assert!(banned.is_some_and(|c| c.banned));
  assert!(
    !banned_page
      .items
      .iter()
      .any(|c| c.community.id == hidden.id)
  );
  assert!(
    !banned_page
      .items
      .iter()
      .any(|c| c.community.id == other_local.id)
  );

  let searchable = create_owned_community(
    pool,
    first.instance.id,
    first.local_site.id,
    format!("find{suffix}"),
  )
  .await?;
  let searched = admin_list_communities(
    Query(AdminListCommunities {
      search_term: Some("FIND".into()),
      ..Default::default()
    }),
    web_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(searched.items.len(), 1);
  assert_eq!(searched.items[0].community.id, searchable.id);

  let page_a = create_owned_community(
    pool,
    first.instance.id,
    first.local_site.id,
    format!("pagema{suffix}"),
  )
  .await?;
  let page_b = create_owned_community(
    pool,
    first.instance.id,
    first.local_site.id,
    format!("pagemb{suffix}"),
  )
  .await?;
  let first_page = admin_list_communities(
    Query(AdminListCommunities {
      search_term: Some("pagem".into()),
      limit: Some(1),
      ..Default::default()
    }),
    web_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?
  .0;
  assert_eq!(first_page.items.len(), 1);
  let next = first_page.next_page.clone();
  assert!(next.is_some());
  let second_page = admin_list_communities(
    Query(AdminListCommunities {
      search_term: Some("pagem".into()),
      limit: Some(1),
      page_cursor: next,
      ..Default::default()
    }),
    web_context.clone(),
    admin,
    first_tenant,
  )
  .await?
  .0;
  assert_eq!(second_page.items.len(), 1);
  assert_ne!(
    first_page.items[0].community.id,
    second_page.items[0].community.id
  );
  assert!(
    [page_a.id, page_b.id].contains(&second_page.items[0].community.id)
      || [page_a.id, page_b.id].contains(&first_page.items[0].community.id)
  );

  Instance::delete(pool, remote_instance.id).await?;
  Instance::delete(pool, second_instance.id).await?;
  first.delete(pool).await
}

#[tokio::test]
#[serial]
async fn person_content_api_omits_content_without_site_presence() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let second = TestData::create(pool).await?;
  let (first_context, first_tenant) = site_context(&base, first.local_site.id).await?;
  let (second_context, second_tenant) = site_context(&base, second.local_site.id).await?;
  let unique = unique_suffix();
  let suffix = (unique % 1_000_000) as u32;

  let public_community = create_owned_community(
    pool,
    second.instance.id,
    second.local_site.id,
    format!("pcpub{suffix}"),
  )
  .await?;
  let local_only_community = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(true),
      origin_local_site_id: Some(second.local_site.id),
      visibility: Some(CommunityVisibility::LocalOnlyPublic),
      ..CommunityInsertForm::new(
        second.instance.id,
        format!("pcloc{suffix}"),
        "key".into(),
      )
    },
  )
  .await?;
  let private_community = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(true),
      origin_local_site_id: Some(second.local_site.id),
      visibility: Some(CommunityVisibility::Private),
      ..CommunityInsertForm::new(
        second.instance.id,
        format!("pcpriv{suffix}"),
        "key".into(),
      )
    },
  )
  .await?;

  let author = Person::create(
    pool,
    &PersonInsertForm {
      local: Some(true),
      origin_local_site_id: Some(second.local_site.id),
      ..PersonInsertForm::test_form(second.instance.id, &format!("pcauthor{suffix}"))
    },
  )
  .await?;
  let public_post = create_site_post(
    pool,
    author.id,
    second.local_site.id,
    public_community.id,
    "public post",
  )
  .await?;
  let local_post = create_site_post(
    pool,
    author.id,
    second.local_site.id,
    local_only_community.id,
    "local post",
  )
  .await?;
  let _private_post = create_site_post(
    pool,
    author.id,
    second.local_site.id,
    private_community.id,
    "private post",
  )
  .await?;
  let deleted_post = create_site_post(
    pool,
    author.id,
    second.local_site.id,
    public_community.id,
    "deleted post",
  )
  .await?;
  Post::update(
    pool,
    deleted_post.id,
    &PostUpdateForm {
      deleted: Some(true),
      ..Default::default()
    },
  )
  .await?;
  let removed_post = create_site_post(
    pool,
    author.id,
    second.local_site.id,
    public_community.id,
    "removed post",
  )
  .await?;
  set_post_site_removed(pool, second.local_site.id, removed_post.id, true).await?;

  let username = format!("{}@{}", author.name, second.local_site.hostname);
  let request = |person_id| ListPersonContent {
    type_: None,
    person_id,
    username: None,
    community_id: None,
    community_name: None,
    page_cursor: None,
    limit: None,
  };

  let first_content = list_person_content(
    Query(ListPersonContent {
      username: Some(username.clone()),
      ..request(None)
    }),
    first_context,
    None,
    first_tenant,
  )
  .await?;
  assert!(first_content.0.items.is_empty());

  let second_content = list_person_content(
    Query(request(Some(author.id))),
    second_context,
    None,
    second_tenant,
  )
  .await?;
  let ids: Vec<_> = second_content
    .0
    .items
    .iter()
    .filter_map(|view| view.to_post_view().map(|post| post.post.id))
    .collect();
  assert_eq!(2, ids.len());
  assert!(ids.contains(&public_post.id));
  assert!(ids.contains(&local_post.id));

  first.delete(pool).await?;
  second.delete(pool).await
}

#[tokio::test]
#[serial]
async fn invisible_community_interactions_and_notification_settings_are_rejected(
) -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let second = TestData::create(pool).await?;
  let admin = create_admin(pool, &first).await?;
  let (first_context, first_tenant) = site_context(&base, first.local_site.id).await?;
  let unique = unique_suffix();
  let suffix = (unique % 1_000_000) as u32;

  let invisible = create_owned_community(
    pool,
    second.instance.id,
    second.local_site.id,
    format!("invis{suffix}"),
  )
  .await?;
  let invisible_post = create_site_post(
    pool,
    second.person.id,
    second.local_site.id,
    invisible.id,
    "invisible post",
  )
  .await?;

  let visible = create_owned_community(
    pool,
    second.instance.id,
    second.local_site.id,
    format!("visible{suffix}"),
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, visible.id).await?;
  let visible_post = create_site_post(
    pool,
    second.person.id,
    second.local_site.id,
    visible.id,
    "visible post",
  )
  .await?;
  ensure_post_site(pool, first.local_site.id, visible_post.id).await?;

  let private = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(true),
      origin_local_site_id: Some(second.local_site.id),
      visibility: Some(CommunityVisibility::Private),
      ..CommunityInsertForm::new(
        second.instance.id,
        format!("private{suffix}"),
        "key".into(),
      )
    },
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, private.id).await?;

  assert!(
    check_community_user_action(&admin, &invisible, pool)
      .await
      .is_err()
  );

  assert!(
    follow_community(
      Json(FollowCommunity {
        community_id: invisible.id,
        follow: true,
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    CommunityActions::read(pool, invisible.id, admin.person.id)
      .await
      .is_err()
  );

  let invisible_comment = Comment::create(
    pool,
    &CommentInsertForm {
      origin_local_site_id: Some(second.local_site.id),
      ..CommentInsertForm::new(
        second.person.id,
        invisible_post.id,
        invisible.id,
        "invisible comment".into(),
      )
    },
    None,
  )
  .await?;
  let post_count_before = {
    let conn = &mut get_conn(pool).await?;
    post::table
      .filter(post::community_id.eq(invisible.id))
      .count()
      .get_result::<i64>(conn)
      .await?
  };
  let comment_count_before = {
    let conn = &mut get_conn(pool).await?;
    comment::table
      .filter(comment::post_id.eq(invisible_post.id))
      .count()
      .get_result::<i64>(conn)
      .await?
  };
  assert!(
    create_post(
      Json(CreatePost {
        name: "invisible new post".into(),
        community_id: invisible.id,
        ..Default::default()
      }),
      first_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    create_comment(
      Json(CreateComment {
        content: "invisible new comment".into(),
        post_id: invisible_post.id,
        parent_id: None,
        language_id: None,
      }),
      first_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    like_post(
      Json(CreatePostLike {
        post_id: invisible_post.id,
        is_upvote: Some(true),
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    like_comment(
      Json(CreateCommentLike {
        comment_id: invisible_comment.id,
        is_upvote: Some(true),
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    PostActions::read(pool, invisible_post.id, admin.person.id)
      .await
      .is_err()
  );
  assert!(
    CommentActions::read(pool, invisible_comment.id, admin.person.id)
      .await
      .is_err()
  );
  {
    let conn = &mut get_conn(pool).await?;
    let post_count = post::table
      .filter(post::community_id.eq(invisible.id))
      .count()
      .get_result::<i64>(conn)
      .await?;
    let comment_count = comment::table
      .filter(comment::post_id.eq(invisible_post.id))
      .count()
      .get_result::<i64>(conn)
      .await?;
    assert_eq!(post_count_before, post_count);
    assert_eq!(comment_count_before, comment_count);
  }

  assert!(
    create_community_report(
      Json(CreateCommunityReport {
        community_id: invisible.id,
        reason: "bad".into(),
      }),
      first_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );
  {
    let conn = &mut get_conn(pool).await?;
    let count = community_report::table
      .filter(community_report::community_id.eq(invisible.id))
      .count()
      .get_result::<i64>(conn)
      .await?;
    assert_eq!(0, count);
  }

  assert!(
    edit_community_notifications(
      Json(EditCommunityNotifications {
        community_id: invisible.id,
        mode: CommunityNotificationsMode::AllPosts,
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    CommunityActions::read(pool, invisible.id, admin.person.id)
      .await
      .is_err()
  );
  assert!(
    edit_community_notifications(
      Json(EditCommunityNotifications {
        community_id: private.id,
        mode: CommunityNotificationsMode::AllPosts,
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    CommunityActions::read(pool, private.id, admin.person.id)
      .await
      .is_err()
  );

  let member_person = Person::create(
    pool,
    &PersonInsertForm {
      local: Some(true),
      origin_local_site_id: Some(first.local_site.id),
      ..PersonInsertForm::test_form(first.instance.id, &format!("member{suffix}"))
    },
  )
  .await?;
  let member_local_user = LocalUser::create(
    pool,
    &LocalUserInsertForm {
      local_site_id: first.local_site.id,
      ..LocalUserInsertForm::test_form(member_person.id)
    },
    vec![],
  )
  .await?;
  let member = LocalUserView::read(pool, member_local_user.id).await?;
  follow_community(
    Json(FollowCommunity {
      community_id: private.id,
      follow: true,
    }),
    first_context.clone(),
    member.clone(),
  )
  .await?;
  assert_eq!(
    Some(CommunityFollowerState::ApprovalRequired),
    CommunityActions::read(pool, private.id, member.person.id)
      .await?
      .follow_state
  );
  drain_activity_queue().await;

  follow_community(
    Json(FollowCommunity {
      community_id: private.id,
      follow: true,
    }),
    first_context.clone(),
    admin.clone(),
  )
  .await?;
  assert_eq!(
    Some(CommunityFollowerState::Accepted),
    CommunityActions::read(pool, private.id, admin.person.id)
      .await?
      .follow_state
  );
  drain_activity_queue().await;
  edit_community_notifications(
    Json(EditCommunityNotifications {
      community_id: private.id,
      mode: CommunityNotificationsMode::AllPostsAndComments,
    }),
    first_context.clone(),
    admin.clone(),
  )
  .await?;
  assert_eq!(
    Some(CommunityNotificationsMode::AllPostsAndComments),
    CommunityActions::read(pool, private.id, admin.person.id)
      .await?
      .notifications
  );

  let mut banned_admin = admin.clone();
  banned_admin.banned = true;
  assert!(
    edit_community_notifications(
      Json(EditCommunityNotifications {
        community_id: visible.id,
        mode: CommunityNotificationsMode::AllPosts,
      }),
      first_context.clone(),
      banned_admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    CommunityActions::read(pool, visible.id, admin.person.id)
      .await
      .is_err()
  );

  assert!(
    edit_post_notifications(
      Json(EditPostNotifications {
        post_id: invisible_post.id,
        mode: PostNotificationsMode::AllComments,
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    PostActions::read(pool, invisible_post.id, admin.person.id)
      .await
      .is_err()
  );
  assert!(
    edit_post_notifications(
      Json(EditPostNotifications {
        post_id: visible_post.id,
        mode: PostNotificationsMode::AllComments,
      }),
      first_context.clone(),
      banned_admin,
    )
    .await
    .is_err()
  );
  edit_post_notifications(
    Json(EditPostNotifications {
      post_id: visible_post.id,
      mode: PostNotificationsMode::AllComments,
    }),
    first_context,
    admin.clone(),
  )
  .await?;
  assert_eq!(
    Some(PostNotificationsMode::AllComments),
    PostActions::read(pool, visible_post.id, admin.person.id)
      .await?
      .notifications
  );

  assert_no_queued_activity(&[first.local_site.id]).await;
  first.delete(pool).await?;
  second.delete(pool).await
}

#[tokio::test]
#[serial]
async fn multi_community_changes_require_owning_site_admin() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let second = TestData::create(pool).await?;
  let admin = create_admin(pool, &first).await?;
  let second_admin = create_admin(pool, &second).await?;
  let (first_context, first_tenant) = site_context(&base, first.local_site.id).await?;
  let (second_context, second_tenant) = site_context(&base, second.local_site.id).await?;
  let (third_instance, _, third_local_site) = create_extra_site(pool, "mc-third").await?;
  let suffix = (unique_suffix() % 1_000_000) as u32;

  let multi = MultiCommunity::create(
    pool,
    &MultiCommunityInsertForm {
      local: Some(true),
      origin_local_site_id: Some(second.local_site.id),
      ..MultiCommunityInsertForm::new(
        second.person.id,
        second.instance.id,
        format!("mc{suffix}"),
        "key".into(),
      )
    },
  )
  .await?;
  ensure_multi_community_site(pool, second.local_site.id, multi.id).await?;
  let original_title = multi.title.clone();

  assert!(
    edit_multi_community(
      Json(EditMultiCommunity {
        id: multi.id,
        title: Some("hacked".into()),
        summary: None,
        sidebar: None,
        deleted: None,
      }),
      first_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );
  assert_eq!(original_title, MultiCommunity::read(pool, multi.id).await?.title);
  assert_no_queued_activity(&[first.local_site.id, second.local_site.id]).await;

  edit_multi_community(
    Json(EditMultiCommunity {
      id: multi.id,
      title: Some("owned edit".into()),
      summary: None,
      sidebar: None,
      deleted: None,
    }),
    second_context.clone(),
    second_admin.clone(),
    second_tenant.clone(),
  )
  .await?;
  assert_eq!(
    Some("owned edit".to_string()),
    MultiCommunity::read(pool, multi.id).await?.title
  );
  drain_activity_queue().await;

  let community_b = create_owned_community(
    pool,
    second.instance.id,
    second.local_site.id,
    format!("mcentry{suffix}"),
  )
  .await?;
  assert!(
    create_multi_community_entry(
      Json(CreateOrDeleteMultiCommunityEntry {
        id: multi.id,
        community_id: community_b.id,
      }),
      first_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    MultiCommunityEntry::list_community_ids(pool, multi.id)
      .await?
      .is_empty()
  );

  create_multi_community_entry(
    Json(CreateOrDeleteMultiCommunityEntry {
      id: multi.id,
      community_id: community_b.id,
    }),
    second_context.clone(),
    second_admin.clone(),
    second_tenant.clone(),
  )
  .await?;
  drain_activity_queue().await;
  assert_eq!(
    vec![community_b.id],
    MultiCommunityEntry::list_community_ids(pool, multi.id).await?
  );

  let third_community = create_owned_community(
    pool,
    third_instance.id,
    third_local_site.id,
    format!("mcthird{suffix}"),
  )
  .await?;
  assert!(
    create_multi_community_entry(
      Json(CreateOrDeleteMultiCommunityEntry {
        id: multi.id,
        community_id: third_community.id,
      }),
      second_context.clone(),
      second_admin.clone(),
      second_tenant.clone(),
    )
    .await
    .is_err()
  );
  assert_eq!(
    vec![community_b.id],
    MultiCommunityEntry::list_community_ids(pool, multi.id).await?
  );

  assert!(
    delete_multi_community_entry(
      Json(CreateOrDeleteMultiCommunityEntry {
        id: multi.id,
        community_id: community_b.id,
      }),
      first_context,
      admin,
      first_tenant,
    )
    .await
    .is_err()
  );
  assert_eq!(
    vec![community_b.id],
    MultiCommunityEntry::list_community_ids(pool, multi.id).await?
  );
  assert_no_queued_activity(&[first.local_site.id, second.local_site.id]).await;

  first.delete(pool).await?;
  second.delete(pool).await?;
  Instance::delete(pool, third_instance.id).await?;
  Ok(())
}

#[tokio::test]
#[serial]
async fn community_feature_post_requires_community_moderator() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let second = TestData::create(pool).await?;
  let admin = create_admin(pool, &first).await?;
  let (first_context, _) = site_context(&base, first.local_site.id).await?;
  let suffix = (unique_suffix() % 1_000_000) as u32;

  let community = create_owned_community(
    pool,
    second.instance.id,
    second.local_site.id,
    format!("feat{suffix}"),
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, community.id).await?;
  let post = create_site_post(
    pool,
    second.person.id,
    second.local_site.id,
    community.id,
    "feature target",
  )
  .await?;
  ensure_post_site(pool, first.local_site.id, post.id).await?;
  let modlog_before = {
    let conn = &mut get_conn(pool).await?;
    modlog::table.count().get_result::<i64>(conn).await?
  };

  assert!(
    feature_post(
      Json(FeaturePost {
        post_id: post.id,
        featured: true,
        feature_type: PostFeatureType::Community,
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(!Post::read(pool, post.id).await?.featured_community);
  assert_eq!(modlog_before, {
    let conn = &mut get_conn(pool).await?;
    modlog::table.count().get_result::<i64>(conn).await?
  });
  assert_no_queued_activity(&[first.local_site.id]).await;

  CommunityActions::join(pool, &CommunityModeratorForm::new(community.id, admin.person.id))
    .await?;
  feature_post(
    Json(FeaturePost {
      post_id: post.id,
      featured: true,
      feature_type: PostFeatureType::Community,
    }),
    first_context.clone(),
    admin.clone(),
  )
  .await?;
  assert!(Post::read(pool, post.id).await?.featured_community);
  drain_activity_queue().await;

  let local_post = create_site_post(
    pool,
    second.person.id,
    second.local_site.id,
    community.id,
    "local feature target",
  )
  .await?;
  ensure_post_site(pool, first.local_site.id, local_post.id).await?;
  let missing_presence_post = create_site_post(
    pool,
    second.person.id,
    second.local_site.id,
    community.id,
    "missing presence feature target",
  )
  .await?;
  assert!(
    feature_post(
      Json(FeaturePost {
        post_id: missing_presence_post.id,
        featured: true,
        feature_type: PostFeatureType::Local,
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    post_site::table
      .find((first.local_site.id, missing_presence_post.id))
      .select(post_site::featured)
      .first::<bool>(&mut *get_conn(pool).await?)
      .await
      .is_err()
  );
  feature_post(
    Json(FeaturePost {
      post_id: local_post.id,
      featured: true,
      feature_type: PostFeatureType::Local,
    }),
    first_context.clone(),
    admin,
  )
  .await?;
  assert!(!Post::read(pool, local_post.id).await?.featured_community);
  assert!(
    post_site::table
      .find((first.local_site.id, local_post.id))
      .select(post_site::featured)
      .first::<bool>(&mut *get_conn(pool).await?)
      .await?
  );

  first.delete(pool).await?;
  second.delete(pool).await
}

#[tokio::test]
#[serial]
async fn community_transfer_requires_top_mod_or_owning_site_admin() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let second = TestData::create(pool).await?;
  let admin = create_admin(pool, &first).await?;
  let second_admin = create_admin(pool, &second).await?;
  let (first_context, _) = site_context(&base, first.local_site.id).await?;
  let (second_context, _) = site_context(&base, second.local_site.id).await?;
  let first_web = actix_web::web::Data::new(first_context.app_data().clone());
  let second_web = actix_web::web::Data::new(second_context.app_data().clone());
  let suffix = (unique_suffix() % 1_000_000) as u32;

  let community = create_owned_community(
    pool,
    second.instance.id,
    second.local_site.id,
    format!("transfer{suffix}"),
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, community.id).await?;
  CommunityActions::join(
    pool,
    &CommunityModeratorForm {
      community_id: community.id,
      person_id: second.person.id,
      became_moderator_at: Utc::now() - chrono::Duration::seconds(10),
    },
  )
  .await?;
  CommunityActions::join(pool, &CommunityModeratorForm::new(community.id, admin.person.id))
    .await?;

  assert!(
    transfer_community(
      Json(TransferCommunity {
        community_id: community.id,
        person_id: second.person.id,
      }),
      first_web.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  transfer_community(
    Json(TransferCommunity {
      community_id: community.id,
      person_id: second.person.id,
    }),
    second_web,
    second_admin,
  )
  .await?;

  let top_mod_community = create_owned_community(
    pool,
    second.instance.id,
    second.local_site.id,
    format!("topmod{suffix}"),
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, top_mod_community.id).await?;
  CommunityActions::join(
    pool,
    &CommunityModeratorForm {
      community_id: top_mod_community.id,
      person_id: admin.person.id,
      became_moderator_at: Utc::now() - chrono::Duration::seconds(10),
    },
  )
  .await?;
  CommunityActions::join(
    pool,
    &CommunityModeratorForm::new(top_mod_community.id, second.person.id),
  )
  .await?;
  transfer_community(
    Json(TransferCommunity {
      community_id: top_mod_community.id,
      person_id: second.person.id,
    }),
    first_web.clone(),
    admin.clone(),
  )
  .await?;

  let hidden_community = create_owned_community(
    pool,
    second.instance.id,
    second.local_site.id,
    format!("hidden{suffix}"),
  )
  .await?;
  assert!(
    transfer_community(
      Json(TransferCommunity {
        community_id: hidden_community.id,
        person_id: second.person.id,
      }),
      first_web,
      admin,
    )
    .await
    .is_err()
  );

  first.delete(pool).await?;
  second.delete(pool).await
}

#[tokio::test]
#[serial]
async fn admin_community_ban_is_site_scoped_reversible_and_audited() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let admin = create_admin(pool, &first).await?;
  let (first_context, first_tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(first_context.app_data().clone());
  let unique = unique_suffix();
  let suffix = (unique % 1_000_000) as u32;

  let (second_instance, _, second_local_site) = create_extra_site(pool, "admin-ban-other").await?;
  let (remote_instance, _, _) = create_extra_site(pool, "admin-ban-remote").await?;
  let remote = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(false),
      ..CommunityInsertForm::new(remote_instance.id, format!("brem{suffix}"), "key".into())
    },
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, remote.id).await?;
  ensure_community_site(pool, second_local_site.id, remote.id).await?;

  let canonical_before = Community::read(pool, remote.id).await?;
  let second_removed_before = {
    let conn = &mut get_conn(pool).await?;
    community_site::table
      .find((second_local_site.id, remote.id))
      .select(community_site::removed)
      .first::<bool>(conn)
      .await?
  };

  drain_activity_queue().await;
  let banned = admin_ban_community(
    Json(AdminBanCommunity {
      community_id: remote.id,
      banned: true,
      reason: "spam".into(),
    }),
    web_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?
  .0;
  assert!(banned.banned);
  assert!(CommunityBan::is_banned_for_site(pool, first.local_site.id, remote.id).await?);
  assert!(!CommunityBan::is_banned_for_site(pool, second_local_site.id, remote.id).await?);
  assert_eq!(canonical_before, Community::read(pool, remote.id).await?);
  assert_no_queued_activity(&[first.local_site.id]).await;

  let second_removed_after = {
    let conn = &mut get_conn(pool).await?;
    community_site::table
      .find((second_local_site.id, remote.id))
      .select(community_site::removed)
      .first::<bool>(conn)
      .await?
  };
  assert_eq!(second_removed_before, second_removed_after);

  let log_rows = {
    let conn = &mut get_conn(pool).await?;
    modlog::table
      .filter(modlog::kind.eq(ModlogKind::AdminBanCommunity))
      .filter(modlog::target_community_id.eq(Some(remote.id)))
      .select((
        modlog::mod_id,
        modlog::is_revert,
        modlog::reason,
        modlog::target_instance_id,
      ))
      .load::<(PersonId, bool, Option<String>, Option<InstanceId>)>(conn)
      .await?
  };
  assert_eq!(log_rows.len(), 1);
  assert_eq!(log_rows[0].0, admin.person.id);
  assert!(!log_rows[0].1);
  assert_eq!(log_rows[0].2.as_deref(), Some("spam"));
  assert_eq!(log_rows[0].3, Some(remote.instance_id));

  admin_ban_community(
    Json(AdminBanCommunity {
      community_id: remote.id,
      banned: true,
      reason: "spam again".into(),
    }),
    web_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?;
  let repeated_count = {
    let conn = &mut get_conn(pool).await?;
    modlog::table
      .filter(modlog::kind.eq(ModlogKind::AdminBanCommunity))
      .filter(modlog::target_community_id.eq(Some(remote.id)))
      .count()
      .get_result::<i64>(conn)
      .await?
  };
  assert_eq!(repeated_count, 1);

  let unbanned = admin_ban_community(
    Json(AdminBanCommunity {
      community_id: remote.id,
      banned: false,
      reason: "resolved".into(),
    }),
    web_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?
  .0;
  assert!(!unbanned.banned);
  assert!(!CommunityBan::is_banned_for_site(pool, first.local_site.id, remote.id).await?);
  let unban_rows = {
    let conn = &mut get_conn(pool).await?;
    modlog::table
      .filter(modlog::kind.eq(ModlogKind::AdminBanCommunity))
      .filter(modlog::target_community_id.eq(Some(remote.id)))
      .order_by(modlog::id.asc())
      .select((modlog::is_revert, modlog::reason))
      .load::<(bool, Option<String>)>(conn)
      .await?
  };
  assert_eq!(unban_rows.len(), 2);
  assert!(unban_rows[1].0);
  assert_eq!(unban_rows[1].1.as_deref(), Some("resolved"));

  let local = create_owned_community(
    pool,
    first.instance.id,
    first.local_site.id,
    format!("lban{suffix}"),
  )
  .await?;
  assert!(
    admin_ban_community(
      Json(AdminBanCommunity {
        community_id: local.id,
        banned: true,
        reason: "invalid".into(),
      }),
      web_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );

  let invisible = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(false),
      ..CommunityInsertForm::new(remote_instance.id, format!("inv{suffix}"), "key".into())
    },
  )
  .await?;
  assert!(
    admin_ban_community(
      Json(AdminBanCommunity {
        community_id: invisible.id,
        banned: true,
        reason: "invalid".into(),
      }),
      web_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    admin_ban_community(
      Json(AdminBanCommunity {
        community_id: remote.id,
        banned: true,
        reason: "   ".into(),
      }),
      web_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );

  let member_person = Person::create(
    pool,
    &PersonInsertForm {
      origin_local_site_id: Some(first.local_site.id),
      ..PersonInsertForm::test_form(first.instance.id, &format!("banm{suffix}"))
    },
  )
  .await?;
  LocalUser::create(
    pool,
    &LocalUserInsertForm {
      local_site_id: first.local_site.id,
      ..LocalUserInsertForm::test_form(member_person.id)
    },
    vec![],
  )
  .await?;
  let member = LocalUserView::read_person(pool, member_person.id).await?;
  assert!(
    admin_ban_community(
      Json(AdminBanCommunity {
        community_id: remote.id,
        banned: true,
        reason: "not admin".into(),
      }),
      web_context.clone(),
      member,
      first_tenant,
    )
    .await
    .is_err()
  );
  let final_count = {
    let conn = &mut get_conn(pool).await?;
    modlog::table
      .filter(modlog::kind.eq(ModlogKind::AdminBanCommunity))
      .filter(modlog::target_community_id.eq(Some(remote.id)))
      .count()
      .get_result::<i64>(conn)
      .await?
  };
  assert_eq!(final_count, 2);
  assert_no_queued_activity(&[first.local_site.id]).await;

  Instance::delete(pool, remote_instance.id).await?;
  Instance::delete(pool, second_instance.id).await?;
  first.delete(pool).await
}

#[tokio::test]
#[serial]
async fn banned_community_is_hidden_and_unban_restores_content() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let admin = create_admin(pool, &first).await?;
  let (first_context, first_tenant) = site_context(&base, first.local_site.id).await?;
  let web_context = actix_web::web::Data::new(first_context.app_data().clone());
  let unique = unique_suffix();
  let suffix = (unique % 1_000_000) as u32;

  let (remote_instance, _, _) = create_extra_site(pool, "admin-hidden-remote").await?;
  let remote = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(false),
      ..CommunityInsertForm::new(remote_instance.id, format!("hrem{suffix}"), "key".into())
    },
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, remote.id).await?;
  let author = Person::create(
    pool,
    &PersonInsertForm {
      local: Some(false),
      origin_local_site_id: None,
      ..PersonInsertForm::test_form(remote_instance.id, &format!("hauth{suffix}"))
    },
  )
  .await?;
  let post = Post::create(
    pool,
    &PostInsertForm {
      local: Some(false),
      origin_local_site_id: None,
      ap_id: Some(Url::parse(&format!("https://{}/post/{unique}", remote_instance.domain))?.into()),
      ..PostInsertForm::new(format!("hidden post {unique}"), author.id, remote.id)
    },
  )
  .await?;
  ensure_post_site(pool, first.local_site.id, post.id).await?;
  let comment = Comment::create(
    pool,
    &CommentInsertForm {
      local: Some(false),
      origin_local_site_id: None,
      ap_id: Some(
        Url::parse(&format!(
          "https://{}/comment/{unique}",
          remote_instance.domain
        ))?
        .into(),
      ),
      ..CommentInsertForm::new(author.id, post.id, remote.id, "hidden comment".into())
    },
    None,
  )
  .await?;
  ensure_comment_site(pool, first.local_site.id, comment.id).await?;
  CommunityActions::follow(
    pool,
    &CommunityFollowerForm::new(remote.id, admin.person.id, CommunityFollowerState::Accepted),
  )
  .await?;
  PostActions::like(
    pool,
    &PostLikeForm::new(post.id, admin.person.id, Some(true)),
  )
  .await?;
  PostActions::hide(pool, &PostHideForm::new(post.id, admin.person.id)).await?;
  PostActions::save(pool, &PostSavedForm::new(post.id, admin.person.id)).await?;
  Notification::create(
    pool,
    &[NotificationInsertForm::new_post(
      &post,
      admin.person.id,
      NotificationType::Subscribed,
    )],
  )
  .await?;

  admin_ban_community(
    Json(AdminBanCommunity {
      community_id: remote.id,
      banned: true,
      reason: "spam".into(),
    }),
    web_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?;
  drain_activity_queue().await;

  assert!(
    CommunityView::read(
      pool,
      remote.id,
      Some(&admin.local_user),
      true,
      first.local_site.id,
    )
    .await
    .is_err()
  );
  let listed = CommunityQuery {
    local_user: Some(&admin.local_user),
    ..Default::default()
  }
  .list(pool, &first.site, &first.local_site)
  .await?;
  assert!(!listed.items.iter().any(|c| c.community.id == remote.id));
  assert!(
    PostView::read(
      pool,
      post.id,
      Some(&admin.local_user),
      first.instance.id,
      true,
    )
    .await
    .is_err()
  );
  let posts = PostQuery {
    community_id: Some(remote.id),
    local_user: Some(&admin.local_user),
    listing_type: Some(ListingType::All),
    ..Default::default()
  }
  .list(pool, &first.site, &first.local_site)
  .await?;
  assert!(posts.items.is_empty());
  assert!(
    CommentView::read(pool, comment.id, Some(&admin.local_user), first.instance.id,)
      .await
      .is_err()
  );
  let comments = CommentQuery {
    community_id: Some(remote.id),
    local_user: Some(&admin.local_user),
    listing_type: Some(ListingType::All),
    ..Default::default()
  }
  .list(pool, &first.site, &first.local_site)
  .await?;
  assert!(comments.items.is_empty());
  let content = PersonContentCombinedQuery {
    creator_id: author.id,
    ..Default::default()
  }
  .list(pool, Some(&admin), first.instance.id, first.local_site.id)
  .await?;
  assert!(content.items.is_empty());
  let saved = PersonSavedCombinedQuery::default()
    .list(pool, &admin)
    .await?;
  assert!(saved.items.is_empty());
  let liked = PersonLikedCombinedQuery::default()
    .list(pool, &admin)
    .await?;
  assert!(liked.items.is_empty());
  let hidden_posts = PostView::list_hidden(pool, &admin.person, None, None, None).await?;
  assert!(hidden_posts.items.is_empty());
  assert_eq!(
    NotificationView::get_unread_count(pool, &admin.person, false).await?,
    0
  );
  let notifications = NotificationQuery::default()
    .list(pool, &admin.person)
    .await?;
  assert!(notifications.items.is_empty());
  assert!(
    check_community_user_action(&admin, &remote, pool)
      .await
      .is_err()
  );
  assert!(
    follow_community(
      Json(FollowCommunity {
        community_id: remote.id,
        follow: true,
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert!(
    create_community_report(
      Json(CreateCommunityReport {
        community_id: remote.id,
        reason: "bad".into(),
      }),
      first_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );
  let report_count = {
    let conn = &mut get_conn(pool).await?;
    community_report::table
      .filter(community_report::community_id.eq(remote.id))
      .count()
      .get_result::<i64>(conn)
      .await?
  };
  assert_eq!(report_count, 0);
  assert_no_queued_activity(&[first.local_site.id]).await;

  admin_ban_community(
    Json(AdminBanCommunity {
      community_id: remote.id,
      banned: false,
      reason: "allow again".into(),
    }),
    web_context.clone(),
    admin.clone(),
    first_tenant,
  )
  .await?;
  assert!(
    CommunityView::read(
      pool,
      remote.id,
      Some(&admin.local_user),
      true,
      first.local_site.id,
    )
    .await
    .is_ok()
  );
  assert!(
    PostView::read(
      pool,
      post.id,
      Some(&admin.local_user),
      first.instance.id,
      true,
    )
    .await
    .is_ok()
  );
  assert!(
    CommentView::read(pool, comment.id, Some(&admin.local_user), first.instance.id,)
      .await
      .is_ok()
  );
  let saved_after = PersonSavedCombinedQuery::default()
    .list(pool, &admin)
    .await?;
  assert!(!saved_after.items.is_empty());
  let liked_after = PersonLikedCombinedQuery::default()
    .list(pool, &admin)
    .await?;
  assert!(!liked_after.items.is_empty());
  let hidden_after = PostView::list_hidden(pool, &admin.person, None, None, None).await?;
  assert!(!hidden_after.items.is_empty());
  let notifications_after = NotificationQuery::default()
    .list(pool, &admin.person)
    .await?;
  assert!(!notifications_after.items.is_empty());
  assert_eq!(
    CommunityActions::read(pool, remote.id, admin.person.id)
      .await?
      .follow_state,
    Some(CommunityFollowerState::Accepted)
  );

  Instance::delete(pool, remote_instance.id).await?;
  first.delete(pool).await
}

#[tokio::test]
#[serial]
async fn site_admin_manages_owned_communities_without_mod_role() -> LemmyResult<()> {
  let base = LemmyContext::init_test_context().await;
  let pool = &mut base.pool();
  let first = TestData::create(pool).await?;
  let admin = create_admin(pool, &first).await?;
  let (first_context, first_tenant) = site_context(&base, first.local_site.id).await?;
  let unique = unique_suffix();
  let suffix = (unique % 1_000_000) as u32;

  let owned = create_owned_community(
    pool,
    first.instance.id,
    first.local_site.id,
    format!("mown{suffix}"),
  )
  .await?;
  let (second_instance, _, second_local_site) = create_extra_site(pool, "managed-other").await?;
  let remote = Community::create(
    pool,
    &CommunityInsertForm {
      local: Some(false),
      ..CommunityInsertForm::new(second_instance.id, format!("mrem{suffix}"), "key".into())
    },
  )
  .await?;
  ensure_community_site(pool, first.local_site.id, remote.id).await?;
  ensure_community_site(pool, second_local_site.id, remote.id).await?;

  let owned_title = format!("administrator managed {unique}");
  edit_community(
    Json(EditCommunity {
      community_id: owned.id,
      title: Some(owned_title.clone()),
      ..Default::default()
    }),
    first_context.clone(),
    admin.clone(),
    first_tenant.clone(),
  )
  .await?;
  assert_eq!(
    Community::read(pool, owned.id).await?.title.as_deref(),
    Some(owned_title.as_str())
  );

  let remote_before = Community::read(pool, remote.id).await?;
  assert!(
    edit_community(
      Json(EditCommunity {
        community_id: remote.id,
        title: Some("hijacked".into()),
        ..Default::default()
      }),
      first_context.clone(),
      admin.clone(),
      first_tenant.clone(),
    )
    .await
    .is_err()
  );
  assert_eq!(remote_before, Community::read(pool, remote.id).await?);

  delete_community(
    Json(DeleteCommunity {
      community_id: owned.id,
      deleted: true,
    }),
    first_context.clone(),
    admin.clone(),
  )
  .await?;
  assert!(Community::read(pool, owned.id).await?.deleted);
  assert!(
    delete_community(
      Json(DeleteCommunity {
        community_id: remote.id,
        deleted: true,
      }),
      first_context.clone(),
      admin.clone(),
    )
    .await
    .is_err()
  );
  assert_eq!(remote_before, Community::read(pool, remote.id).await?);

  remove_community(
    Json(RemoveCommunity {
      community_id: remote.id,
      removed: true,
      reason: "local removal".into(),
    }),
    first_context,
    admin,
  )
  .await?;
  assert_eq!(remote_before, Community::read(pool, remote.id).await?);
  let conn = &mut get_conn(pool).await?;
  let first_removed = community_site::table
    .find((first.local_site.id, remote.id))
    .select(community_site::removed)
    .first::<bool>(conn)
    .await?;
  let second_removed = community_site::table
    .find((second_local_site.id, remote.id))
    .select(community_site::removed)
    .first::<bool>(conn)
    .await?;
  assert!(first_removed);
  assert!(!second_removed);
  drain_activity_queue().await;

  Instance::delete(pool, second_instance.id).await?;
  first.delete(pool).await
}
