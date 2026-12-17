use super::{
  admin_ban_community::admin_ban_community, admin_list_communities::admin_list_communities,
  oauth_tenant_tests::site_context,
};
use crate::{
  community::follow::follow_community, reports::community_report::create::create_community_report,
};
use actix_web::web::{Json, Query};
use chrono::Utc;
use diesel::{ExpressionMethods, QueryDsl};
use diesel_async::RunQueryDsl;
use lemmy_api_crud::community::{
  delete::delete_community, remove::remove_community, update::edit_community,
};
use lemmy_api_utils::{
  context::LemmyContext, send_activity::ActivityChannel, utils::check_community_user_action,
};
use lemmy_db_schema::{
  impls::presence::{ensure_comment_site, ensure_community_site, ensure_post_site},
  source::{
    comment::{Comment, CommentInsertForm},
    community::{Community, CommunityActions, CommunityFollowerForm, CommunityInsertForm},
    community_ban::{CommunityBan, CommunityBanForm},
    instance::Instance,
    local_site::{LocalSite, LocalSiteInsertForm},
    local_site_rate_limit::{LocalSiteRateLimit, LocalSiteRateLimitInsertForm},
    local_user::{LocalUser, LocalUserInsertForm},
    notification::{Notification, NotificationInsertForm},
    person::{Person, PersonInsertForm},
    post::{Post, PostActions, PostHideForm, PostInsertForm, PostLikeForm, PostSavedForm},
    site::{Site, SiteUpsertForm},
  },
  test_data::TestData,
  traits::{Followable, Likeable, Saveable},
};
use lemmy_db_schema_file::{
  InstanceId, PersonId,
  enums::{CommunityFollowerState, ListingType, ModlogKind, NotificationType},
  schema::{community_report, community_site, modlog},
};
use lemmy_db_views_comment::{CommentView, impls::CommentQuery};
use lemmy_db_views_community::{
  CommunityView,
  api::{
    AdminBanCommunity, AdminCommunityScope, AdminListCommunities, DeleteCommunity, EditCommunity,
    FollowCommunity, RemoveCommunity,
  },
  impls::CommunityQuery,
};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_notification::{NotificationView, impls::NotificationQuery};
use lemmy_db_views_person_content_combined::impls::PersonContentCombinedQuery;
use lemmy_db_views_person_liked_combined::impls::PersonLikedCombinedQuery;
use lemmy_db_views_person_saved_combined::impls::PersonSavedCombinedQuery;
use lemmy_db_views_post::{PostView, impls::PostQuery};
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

async fn drain_activity_queue() {
  while tokio::time::timeout(
    Duration::from_millis(5),
    ActivityChannel::retrieve_activity(),
  )
  .await
  .is_ok()
  {}
}

async fn assert_no_queued_activity() {
  assert!(
    tokio::time::timeout(
      Duration::from_millis(20),
      ActivityChannel::retrieve_activity()
    )
    .await
    .is_err()
  );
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
  assert_no_queued_activity().await;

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
  assert_no_queued_activity().await;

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
  .list(pool, Some(&admin), first.instance.id)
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
  assert_no_queued_activity().await;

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
