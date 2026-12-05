use crate::source::placeholder_apub_url;
use chrono::{DateTime, Utc};
use lemmy_db_schema_file::{
  InstanceId, PersonId,
  enums::{CommunityFollowerState, CommunityNotificationsMode, CommunityVisibility, VoteSettings},
  newtypes::{CommunityId, LocalSiteId},
};
use lemmy_diesel_utils::{dburl::DbUrl, sensitive::SensitiveString};
use serde::{Deserialize, Serialize};
use serde_with::skip_serializing_none;
#[cfg(feature = "full")]
use {
  i_love_jesus::CursorKeysModule,
  lemmy_db_schema_file::schema::{community, community_actions},
};

/// Independent community settings used by the policy-aware API.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(export))]
pub struct CommunityPolicy {
  pub access_policy: CommunityAccessPolicy,
  pub require_login: bool,
  pub federated: bool,
  pub directory_visible: bool,
  pub hide_from_aggregate_feeds: bool,
  pub join_policy: CommunityJoinPolicy,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(export))]
pub enum CommunityAccessPolicy {
  Public,
  Unlisted,
  Private,
}

impl CommunityAccessPolicy {
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Public => "public",
      Self::Unlisted => "unlisted",
      Self::Private => "private",
    }
  }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(export))]
pub enum CommunityJoinPolicy {
  Open,
  Approval,
  Closed,
}

impl CommunityJoinPolicy {
  pub fn as_str(self) -> &'static str {
    match self {
      Self::Open => "open",
      Self::Approval => "approval",
      Self::Closed => "closed",
    }
  }
}

impl CommunityPolicy {
  pub fn from_legacy(visibility: CommunityVisibility) -> Self {
    use CommunityVisibility::*;
    Self {
      access_policy: match visibility {
        Unlisted => CommunityAccessPolicy::Unlisted,
        Private | HomeHiddenFollowers => CommunityAccessPolicy::Private,
        _ => CommunityAccessPolicy::Public,
      },
      require_login: visibility == LocalOnlyPrivate,
      federated: visibility.can_federate(),
      directory_visible: true,
      hide_from_aggregate_feeds: matches!(visibility, HomeHiddenPublic | HomeHiddenFollowers),
      join_policy: if visibility.requires_follower_approval() {
        CommunityJoinPolicy::Approval
      } else {
        CommunityJoinPolicy::Open
      },
    }
  }

  /// Return the exact legacy representation, if all settings can be represented.
  pub fn as_legacy(&self) -> Option<CommunityVisibility> {
    use CommunityVisibility::*;
    [
      Public,
      Unlisted,
      Private,
      LocalOnlyPublic,
      LocalOnlyPrivate,
      HomeHiddenPublic,
      HomeHiddenFollowers,
    ]
    .into_iter()
    .find(|visibility| Self::from_legacy(*visibility) == *self)
  }

  pub fn valid(&self) -> bool {
    self.access_policy != CommunityAccessPolicy::Private
      || self.join_policy != CommunityJoinPolicy::Open
  }
}

#[cfg(test)]
mod policy_tests {
  use super::*;

  #[test]
  fn legacy_policies_round_trip() {
    use CommunityVisibility::*;
    for mode in [
      Public,
      Unlisted,
      Private,
      LocalOnlyPublic,
      LocalOnlyPrivate,
      HomeHiddenPublic,
      HomeHiddenFollowers,
    ] {
      let policy = CommunityPolicy::from_legacy(mode);
      assert!(policy.valid());
      assert_eq!(policy.as_legacy(), Some(mode));
    }
  }

  #[test]
  fn non_legacy_policies_cannot_be_round_tripped() {
    let mut policy = CommunityPolicy::from_legacy(CommunityVisibility::Public);
    policy.join_policy = CommunityJoinPolicy::Approval;
    assert!(policy.valid());
    assert_eq!(policy.as_legacy(), None);
    policy.access_policy = CommunityAccessPolicy::Private;
    policy.join_policy = CommunityJoinPolicy::Open;
    assert!(!policy.valid());
  }

  #[test]
  fn legacy_mapping_is_exact_for_all_policy_combinations() {
    let mut representable = 0;
    for access_policy in [
      CommunityAccessPolicy::Public,
      CommunityAccessPolicy::Unlisted,
      CommunityAccessPolicy::Private,
    ] {
      for join_policy in [
        CommunityJoinPolicy::Open,
        CommunityJoinPolicy::Approval,
        CommunityJoinPolicy::Closed,
      ] {
        for require_login in [false, true] {
          for federated in [false, true] {
            for directory_visible in [false, true] {
              for hide_from_aggregate_feeds in [false, true] {
                let policy = CommunityPolicy {
                  access_policy,
                  require_login,
                  federated,
                  directory_visible,
                  hide_from_aggregate_feeds,
                  join_policy,
                };
                assert_eq!(
                  policy.valid(),
                  !(access_policy == CommunityAccessPolicy::Private
                    && join_policy == CommunityJoinPolicy::Open)
                );
                if let Some(legacy) = policy.as_legacy() {
                  assert_eq!(CommunityPolicy::from_legacy(legacy), policy);
                  assert!(policy.valid());
                  representable += 1;
                }
              }
            }
          }
        }
      }
    }
    assert_eq!(representable, 7);
  }
}

#[skip_serializing_none]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[cfg_attr(
  feature = "full",
  derive(Queryable, Selectable, Identifiable, CursorKeysModule)
)]
#[cfg_attr(feature = "full", diesel(table_name = community))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "full", cursor_keys_module(name = community_keys))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
/// A community.
pub struct Community {
  pub id: CommunityId,
  pub name: String,
  /// A longer title, that can contain other characters, and doesn't have to be unique.
  pub title: Option<String>,
  /// A sidebar for the community in markdown.
  pub sidebar: Option<String>,
  /// Whether the community is removed by a mod.
  pub removed: bool,
  pub published_at: DateTime<Utc>,
  pub updated_at: Option<DateTime<Utc>>,
  /// Whether the community has been deleted by its creator.
  pub deleted: bool,
  /// Whether its an NSFW community.
  pub nsfw: bool,
  /// The federated ap_id.
  pub ap_id: DbUrl,
  /// Whether the community is local.
  pub local: bool,
  #[serde(skip)]
  pub private_key: Option<SensitiveString>,
  #[serde(skip)]
  pub public_key: String,
  pub last_refreshed_at: DateTime<Utc>,
  /// A URL for an icon.
  pub icon: Option<DbUrl>,
  /// A URL for a banner.
  pub banner: Option<DbUrl>,
  #[cfg_attr(feature = "ts-rs", ts(skip))]
  #[serde(skip)]
  pub followers_url: Option<DbUrl>,
  #[cfg_attr(feature = "ts-rs", ts(skip))]
  #[serde(skip, default = "placeholder_apub_url")]
  pub inbox_url: DbUrl,
  /// Whether posting is restricted to mods only.
  pub posting_restricted_to_mods: bool,
  pub instance_id: InstanceId,
  /// Url where moderators collection is served over Activitypub
  #[serde(skip)]
  pub moderators_url: Option<DbUrl>,
  /// Url where featured posts collection is served over Activitypub
  #[serde(skip)]
  pub featured_url: Option<DbUrl>,
  pub visibility: CommunityVisibility,
  /// A shorter, one-line summary.
  pub summary: Option<String>,
  #[serde(skip)]
  pub random_number: i16,
  pub subscribers: i32,
  pub posts: i32,
  pub comments: i32,
  /// The number of users with any activity in the last day.
  pub users_active_day: i32,
  /// The number of users with any activity in the last week.
  pub users_active_week: i32,
  /// The number of users with any activity in the last month.
  pub users_active_month: i32,
  /// The number of users with any activity in the last year.
  pub users_active_half_year: i32,
  #[serde(skip)]
  pub hot_rank: f32,
  pub subscribers_local: i32,
  /// Number of any interactions over the last month.
  #[serde(skip)]
  pub interactions_month: i32,
  pub report_count: i16,
  pub unresolved_report_count: i16,
  pub local_removed: bool,
  pub post_upvotes: VoteSettings,
  pub post_downvotes: VoteSettings,
  pub comment_upvotes: VoteSettings,
  pub comment_downvotes: VoteSettings,
  /// The site that owns this local community. NULL for remote communities.
  pub origin_local_site_id: Option<LocalSiteId>,
  pub access_policy: String,
  pub require_login: bool,
  pub federated: bool,
  pub directory_visible: bool,
  pub hide_from_aggregate_feeds: bool,
  pub join_policy: String,
}

impl Community {
  pub fn policy(&self) -> Option<CommunityPolicy> {
    Some(CommunityPolicy {
      access_policy: match self.access_policy.as_str() {
        "public" => CommunityAccessPolicy::Public,
        "unlisted" => CommunityAccessPolicy::Unlisted,
        "private" => CommunityAccessPolicy::Private,
        _ => return None,
      },
      require_login: self.require_login,
      federated: self.federated,
      directory_visible: self.directory_visible,
      hide_from_aggregate_feeds: self.hide_from_aggregate_feeds,
      join_policy: match self.join_policy.as_str() {
        "open" => CommunityJoinPolicy::Open,
        "approval" => CommunityJoinPolicy::Approval,
        "closed" => CommunityJoinPolicy::Closed,
        _ => return None,
      },
    })
  }

  /// Whether this community accepts ActivityPub access and delivery.
  pub fn can_federate(&self) -> bool {
    self.federated
  }

  /// Whether a follow request needs a moderator decision.
  pub fn requires_follower_approval(&self) -> bool {
    self.join_policy == "approval"
  }

  /// Whether content is eligible for anonymous feed and indexing endpoints.
  pub fn can_view_without_login(&self) -> bool {
    !self.require_login && self.access_policy == "public"
  }
}

#[derive(Debug, Clone, derive_new::new)]
#[cfg_attr(feature = "full", derive(Insertable))]
#[cfg_attr(feature = "full", diesel(table_name = community))]
pub struct CommunityInsertForm {
  pub instance_id: InstanceId,
  pub name: String,
  #[new(default)]
  pub title: Option<String>,
  pub public_key: String,
  #[new(default)]
  pub sidebar: Option<String>,
  #[new(default)]
  pub removed: Option<bool>,
  #[new(default)]
  pub published_at: Option<DateTime<Utc>>,
  #[new(default)]
  pub updated_at: Option<DateTime<Utc>>,
  #[new(default)]
  pub deleted: Option<bool>,
  #[new(default)]
  pub nsfw: Option<bool>,
  #[new(default)]
  pub ap_id: Option<DbUrl>,
  #[new(default)]
  pub local: Option<bool>,
  #[new(default)]
  pub private_key: Option<String>,
  #[new(default)]
  pub last_refreshed_at: Option<DateTime<Utc>>,
  #[new(default)]
  pub icon: Option<DbUrl>,
  #[new(default)]
  pub banner: Option<DbUrl>,
  #[new(default)]
  pub followers_url: Option<DbUrl>,
  #[new(default)]
  pub inbox_url: Option<DbUrl>,
  #[new(default)]
  pub moderators_url: Option<DbUrl>,
  #[new(default)]
  pub featured_url: Option<DbUrl>,
  #[new(default)]
  pub posting_restricted_to_mods: Option<bool>,
  #[new(default)]
  pub visibility: Option<CommunityVisibility>,
  #[new(default)]
  pub summary: Option<String>,
  #[new(default)]
  pub local_removed: Option<bool>,
  #[new(default)]
  pub post_upvotes: Option<VoteSettings>,
  #[new(default)]
  pub post_downvotes: Option<VoteSettings>,
  #[new(default)]
  pub comment_upvotes: Option<VoteSettings>,
  #[new(default)]
  pub comment_downvotes: Option<VoteSettings>,
  #[new(default)]
  pub origin_local_site_id: Option<LocalSiteId>,
  #[new(default)]
  pub access_policy: Option<String>,
  #[new(default)]
  pub require_login: Option<bool>,
  #[new(default)]
  pub federated: Option<bool>,
  #[new(default)]
  pub directory_visible: Option<bool>,
  #[new(default)]
  pub hide_from_aggregate_feeds: Option<bool>,
  #[new(default)]
  pub join_policy: Option<String>,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "full", derive(Insertable, AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = community))]
pub struct CommunityUpsertForm {
  pub instance_id: InstanceId,
  pub name: String,
  pub title: Option<Option<String>>,
  pub sidebar: Option<Option<String>>,
  pub removed: Option<bool>,
  pub published_at: Option<DateTime<Utc>>,
  pub updated_at: Option<Option<DateTime<Utc>>>,
  pub deleted: Option<bool>,
  pub nsfw: Option<bool>,
  pub ap_id: Option<DbUrl>,
  pub local: Option<bool>,
  pub public_key: Option<String>,
  pub private_key: Option<Option<String>>,
  pub last_refreshed_at: Option<DateTime<Utc>>,
  pub icon: Option<Option<DbUrl>>,
  pub banner: Option<Option<DbUrl>>,
  pub followers_url: Option<DbUrl>,
  pub inbox_url: Option<DbUrl>,
  pub moderators_url: Option<Option<DbUrl>>,
  pub featured_url: Option<Option<DbUrl>>,
  pub posting_restricted_to_mods: Option<bool>,
  pub visibility: Option<CommunityVisibility>,
  pub summary: Option<Option<String>>,
  pub local_removed: Option<bool>,
  pub post_upvotes: Option<VoteSettings>,
  pub post_downvotes: Option<VoteSettings>,
  pub comment_upvotes: Option<VoteSettings>,
  pub comment_downvotes: Option<VoteSettings>,
  pub origin_local_site_id: Option<LocalSiteId>,
  pub access_policy: Option<String>,
  pub require_login: Option<bool>,
  pub federated: Option<bool>,
  pub directory_visible: Option<bool>,
  pub hide_from_aggregate_feeds: Option<bool>,
  pub join_policy: Option<String>,
}

#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "full", derive(AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = community))]
pub struct CommunityUpdateForm {
  pub name: Option<String>,
  pub title: Option<Option<String>>,
  pub sidebar: Option<Option<String>>,
  pub removed: Option<bool>,
  pub published_at: Option<DateTime<Utc>>,
  pub updated_at: Option<Option<DateTime<Utc>>>,
  pub deleted: Option<bool>,
  pub nsfw: Option<bool>,
  pub ap_id: Option<DbUrl>,
  pub local: Option<bool>,
  pub public_key: Option<String>,
  pub private_key: Option<Option<String>>,
  pub last_refreshed_at: Option<DateTime<Utc>>,
  pub icon: Option<Option<DbUrl>>,
  pub banner: Option<Option<DbUrl>>,
  pub followers_url: Option<DbUrl>,
  pub inbox_url: Option<DbUrl>,
  pub moderators_url: Option<Option<DbUrl>>,
  pub featured_url: Option<Option<DbUrl>>,
  pub posting_restricted_to_mods: Option<bool>,
  pub visibility: Option<CommunityVisibility>,
  pub summary: Option<Option<String>>,
  pub local_removed: Option<bool>,
  pub post_upvotes: Option<VoteSettings>,
  pub post_downvotes: Option<VoteSettings>,
  pub comment_upvotes: Option<VoteSettings>,
  pub comment_downvotes: Option<VoteSettings>,
  pub access_policy: Option<String>,
  pub require_login: Option<bool>,
  pub federated: Option<bool>,
  pub directory_visible: Option<bool>,
  pub hide_from_aggregate_feeds: Option<bool>,
  pub join_policy: Option<String>,
}

#[skip_serializing_none]
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize, Default)]
#[cfg_attr(
  feature = "full",
  derive(Identifiable, Queryable, Selectable, Associations, CursorKeysModule)
)]
#[cfg_attr(
  feature = "full",
  diesel(belongs_to(crate::source::community::Community))
)]
#[cfg_attr(feature = "full", diesel(table_name = community_actions))]
#[cfg_attr(feature = "full", diesel(primary_key(person_id, community_id)))]
#[cfg_attr(feature = "full", diesel(check_for_backend(diesel::pg::Pg)))]
#[cfg_attr(feature = "full", cursor_keys_module(name = community_actions_keys))]
#[cfg_attr(feature = "ts-rs", derive(ts_rs::TS))]
#[cfg_attr(feature = "ts-rs", ts(optional_fields, export))]
pub struct CommunityActions {
  /// When the community was followed.
  pub followed_at: Option<DateTime<Utc>>,
  /// When the community was blocked.
  pub blocked_at: Option<DateTime<Utc>>,
  /// When this user became a moderator.
  pub became_moderator_at: Option<DateTime<Utc>>,
  /// When this user received a ban.
  pub received_ban_at: Option<DateTime<Utc>>,
  /// When their ban expires.
  pub ban_expires_at: Option<DateTime<Utc>>,
  #[serde(skip)]
  pub person_id: PersonId,
  #[serde(skip)]
  pub community_id: CommunityId,
  /// The state of the community follow.
  pub follow_state: Option<CommunityFollowerState>,
  /// The approver of the community follow.
  #[serde(skip)]
  pub follow_approver_id: Option<PersonId>,
  pub notifications: Option<CommunityNotificationsMode>,
  /// For remote users following a local private community, store the ID of the follow activity.
  /// This is so we can send the correct ID back when the follow is accepted or rejected later.
  /// For follows to non-private communities this is not needed as the accept is sent back
  /// immediately.
  #[serde(skip)]
  pub follow_activity_id: Option<DbUrl>,
}

#[derive(Clone, derive_new::new)]
#[cfg_attr(feature = "full", derive(Insertable, AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = community_actions))]
pub struct CommunityModeratorForm {
  pub community_id: CommunityId,
  pub person_id: PersonId,
  #[new(value = "Utc::now()")]
  pub became_moderator_at: DateTime<Utc>,
}

#[derive(Clone, derive_new::new)]
#[cfg_attr(feature = "full", derive(Insertable, AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = community_actions))]
pub struct CommunityPersonBanForm {
  pub community_id: CommunityId,
  pub person_id: PersonId,
  #[new(default)]
  pub ban_expires_at: Option<Option<DateTime<Utc>>>,
  #[new(value = "Utc::now()")]
  pub received_ban_at: DateTime<Utc>,
}

#[derive(Clone, derive_new::new)]
#[cfg_attr(feature = "full", derive(Insertable, AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = community_actions))]
pub struct CommunityFollowerForm {
  pub community_id: CommunityId,
  pub person_id: PersonId,
  pub follow_state: CommunityFollowerState,
  #[new(default)]
  pub follow_approver_id: Option<PersonId>,
  /// Only needed when remote user follows a local, private community.
  #[new(default)]
  pub follow_activity_id: Option<DbUrl>,
  #[new(value = "Utc::now()")]
  pub followed_at: DateTime<Utc>,
}

#[derive(derive_new::new)]
#[cfg_attr(feature = "full", derive(Insertable, AsChangeset))]
#[cfg_attr(feature = "full", diesel(table_name = community_actions))]
pub struct CommunityBlockForm {
  pub community_id: CommunityId,
  pub person_id: PersonId,
  #[new(value = "Utc::now()")]
  pub blocked_at: DateTime<Utc>,
}
