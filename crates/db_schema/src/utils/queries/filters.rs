use diesel::{
  BoolExpressionMethods, ExpressionMethods, JoinOnDsl, QueryDsl,
  helper_types::{Eq, NotEq, Or},
};
use lemmy_db_schema_file::{
  InstanceId,
  aliases::my_instance_persons_actions,
  enums::CommunityFollowerState,
  newtypes::LocalSiteId,
  schema::{
    comment, comment_site, community, community_actions, community_ban, community_site,
    instance_actions, local_site, local_user, person_actions, post, post_site, site,
  },
};

/// Require the community to have a site presence row that is not removed.
#[diesel::dsl::auto_type]
pub fn filter_community_site_visible(local_site_id: LocalSiteId) -> _ {
  diesel::dsl::exists(
    community_site::table
      .filter(community_site::local_site_id.eq(local_site_id))
      .filter(community_site::community_id.eq(community::id))
      .filter(community_site::removed.eq(false)),
  )
}

/// Require the post to have a site presence row that is not removed or ban-removed.
#[diesel::dsl::auto_type]
pub fn filter_post_site_visible(local_site_id: LocalSiteId) -> _ {
  diesel::dsl::exists(
    post_site::table
      .filter(post_site::local_site_id.eq(local_site_id))
      .filter(post_site::post_id.eq(post::id))
      .filter(post_site::removed.eq(false))
      .filter(post_site::ban_removed.eq(false)),
  )
}

/// Require the comment to have a site presence row that is not removed or ban-removed.
#[diesel::dsl::auto_type]
pub fn filter_comment_site_visible(local_site_id: LocalSiteId) -> _ {
  diesel::dsl::exists(
    comment_site::table
      .filter(comment_site::local_site_id.eq(local_site_id))
      .filter(comment_site::comment_id.eq(comment::id))
      .filter(comment_site::removed.eq(false))
      .filter(comment_site::ban_removed.eq(false)),
  )
}

/// Exclude deleted or removed posts and their communities.
#[diesel::dsl::auto_type]
pub fn filter_post_not_deleted_or_removed() -> _ {
  post::deleted
    .eq(false)
    .and(post::removed.eq(false))
    .and(community::deleted.eq(false))
    .and(community::removed.eq(false))
}

/// Exclude deleted or removed comments and their communities.
#[diesel::dsl::auto_type]
pub fn filter_comment_not_deleted_or_removed() -> _ {
  comment::deleted
    .eq(false)
    .and(comment::removed.eq(false))
    .and(community::deleted.eq(false))
    .and(community::removed.eq(false))
}

/// Exclude communities banned on the given site.
#[diesel::dsl::auto_type]
pub fn filter_not_banned_community(local_site_id: LocalSiteId) -> _ {
  diesel::dsl::not(diesel::dsl::exists(
    community_ban::table
      .filter(community_ban::local_site_id.eq(local_site_id))
      .filter(community_ban::community_id.eq(community::id)),
  ))
}

/// Exclude communities banned on the site that owns the given instance.
#[diesel::dsl::auto_type]
pub fn filter_not_banned_community_for_instance(local_instance_id: InstanceId) -> _ {
  diesel::dsl::not(diesel::dsl::exists(
    community_ban::table
      .inner_join(local_site::table.on(local_site::id.eq(community_ban::local_site_id)))
      .inner_join(site::table.on(site::id.eq(local_site::site_id)))
      .filter(site::instance_id.eq(local_instance_id))
      .filter(community_ban::community_id.eq(community::id)),
  ))
}

/// Hide all content from blocked communities and persons. Content from blocked instances is also
/// hidden, unless the user followed the community explicitly.
#[diesel::dsl::auto_type]
pub fn filter_blocked() -> _ {
  instance_actions::blocked_communities_at
    .is_null()
    .or(community_actions::followed_at.is_not_null())
    .and(community_actions::blocked_at.is_null())
    .and(person_actions::blocked_at.is_null())
    .and(
      my_instance_persons_actions
        .field(instance_actions::blocked_persons_at)
        .is_null(),
    )
}

type IsSubscribedType = Eq<community_actions::follow_state, Option<CommunityFollowerState>>;

/// Only an accepted follow counts for reading private community content
pub fn filter_is_subscribed() -> IsSubscribedType {
  community_actions::follow_state.eq(Some(CommunityFollowerState::Accepted))
}

type IsSubscribedOrPendingType = Or<
  Eq<community_actions::follow_state, Option<CommunityFollowerState>>,
  Eq<community_actions::follow_state, Option<CommunityFollowerState>>,
>;

/// Includes pending follows, for listings of the user's own follow requests.
pub fn filter_is_subscribed_or_pending() -> IsSubscribedOrPendingType {
  filter_is_subscribed()
    .or(community_actions::follow_state.eq(Some(CommunityFollowerState::Pending)))
}

fn filter_is_accepted() -> Eq<community_actions::follow_state, Option<CommunityFollowerState>> {
  community_actions::follow_state.eq(Some(CommunityFollowerState::Accepted))
}

/// Exclude communities configured to hide posts from the All feed.
pub fn filter_not_home_hidden() -> Eq<community::hide_from_aggregate_feeds, bool> {
  community::hide_from_aggregate_feeds.eq(false)
}

/// Show only listed or followed communities
pub fn filter_unlisted_or_followed()
-> Or<NotEq<community::access_policy, &'static str>, IsSubscribedType> {
  community::access_policy
    .ne("unlisted")
    .or(filter_is_subscribed())
}

/// Show only non-private or followed communities
type PrivateAccessFilter = Or<
  Or<
    Or<
      NotEq<community::access_policy, &'static str>,
      Eq<community_actions::follow_state, Option<CommunityFollowerState>>,
    >,
    diesel::dsl::IsNotNull<community_actions::became_moderator_at>,
  >,
  local_user::admin,
>;

pub fn filter_private_or_followed() -> PrivateAccessFilter {
  community::access_policy
    .ne("private")
    .or(filter_is_accepted())
    .or(community_actions::became_moderator_at.is_not_null())
    .or(local_user::admin)
}

/// A pending follow alone never grants access to a private community.
pub fn filter_home_hidden_followers_accepted() -> PrivateAccessFilter {
  community::access_policy
    .ne("private")
    .or(filter_is_accepted())
    .or(community_actions::became_moderator_at.is_not_null())
    .or(local_user::admin)
}
