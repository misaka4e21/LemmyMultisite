use diesel::{
  BoolExpressionMethods, ExpressionMethods,
  helper_types::{Eq, NotEq, Or},
};
use lemmy_db_schema_file::{
  aliases::my_instance_persons_actions,
  enums::CommunityFollowerState,
  schema::{community, community_actions, instance_actions, local_user, person_actions},
};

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
