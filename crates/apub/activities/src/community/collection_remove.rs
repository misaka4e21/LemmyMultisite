use crate::{
  activity_lists::AnnouncableActivities, community::send_activity_in_community,
  generate_activity_id, protocol::community::collection_remove::CollectionRemove,
};
use activitypub_federation::{
  config::Data,
  fetch::object_id::ObjectId,
  kinds::activity::RemoveType,
  traits::{Activity, Actor, Object},
};
use diesel::QueryDsl;
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_api_utils::{
  context::LemmyContext,
  notify::notify_mod_action,
  utils::{
    check_community_deleted_removed, check_community_not_banned,
    check_local_user_banned_or_deleted, generate_featured_url, generate_moderators_url,
    lock_local_user_by_person,
  },
};
use lemmy_apub_objects::{
  objects::{community::ApubCommunity, person::ApubPerson, post::ApubPost},
  utils::{
    functions::{generate_to, verify_mod_action_strict, verify_visibility},
    protocol::InCommunity,
  },
};
use lemmy_db_schema::{
  impls::community::CollectionType,
  source::{
    activity::ActivitySendTargets,
    community::{Community, CommunityActions, CommunityModeratorForm},
    local_user::LocalUser,
    modlog::{Modlog, ModlogInsertForm},
    post::{Post, PostUpdateForm},
  },
};
use lemmy_db_schema_file::schema::community as community_table;
use lemmy_db_views_community_moderator::CommunityModeratorView;
use lemmy_diesel_utils::{connection::get_conn, traits::Crud};
use lemmy_utils::error::{LemmyError, LemmyErrorType, LemmyResult, UntranslatedError};
use url::Url;

impl CollectionRemove {
  pub(super) async fn send_remove_mod(
    community: &ApubCommunity,
    removed_mod: &ApubPerson,
    actor: &ApubPerson,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<()> {
    let id = generate_activity_id(RemoveType::Remove, context)?;
    let remove = CollectionRemove {
      actor: actor.id().clone().into(),
      to: generate_to(community)?,
      object: removed_mod.id().clone(),
      target: generate_moderators_url(&community.ap_id)?.into(),
      id: id.clone(),
      cc: vec![community.id().clone()],
      kind: RemoveType::Remove,
      audience: Some(community.ap_id.clone().into()),
    };

    let activity = AnnouncableActivities::CollectionRemove(remove);
    let inboxes = ActivitySendTargets::to_inbox(removed_mod.shared_inbox_or_inbox());
    send_activity_in_community(activity, actor, community, inboxes, true, context).await
  }

  pub(super) async fn send_remove_featured_post(
    community: &ApubCommunity,
    featured_post: &ApubPost,
    actor: &ApubPerson,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<()> {
    let id = generate_activity_id(RemoveType::Remove, context)?;
    let remove = CollectionRemove {
      actor: actor.id().clone().into(),
      to: generate_to(community)?,
      object: featured_post.ap_id.clone().into(),
      target: generate_featured_url(&community.ap_id)?.into(),
      cc: vec![community.id().clone()],
      kind: RemoveType::Remove,
      id: id.clone(),
      audience: Some(community.ap_id.clone().into()),
    };
    let activity = AnnouncableActivities::CollectionRemove(remove);
    send_activity_in_community(
      activity,
      actor,
      community,
      ActivitySendTargets::empty(),
      true,
      context,
    )
    .await
  }
}

#[async_trait::async_trait]
impl Activity for CollectionRemove {
  type DataType = LemmyContext;
  type Error = LemmyError;

  fn id(&self) -> &Url {
    &self.id
  }

  fn actor(&self) -> &Url {
    self.actor.inner()
  }

  async fn verify(&self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    let community = self.community(context).await?;
    verify_visibility(&self.to, &self.cc, &community)?;
    verify_mod_action_strict(&self.actor, &community, context).await?;
    check_community_deleted_removed(&community)?;
    Ok(())
  }

  async fn receive(self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    let target = self.target.into();
    let (community, collection_type) =
      Community::get_by_collection_url(&mut context.pool(), &target).await?;
    let actor = self.actor.dereference(context).await?;
    let local_site_id = context.site_view()?.local_site.id;

    match collection_type {
      CollectionType::Moderators => {
        let remove_mod = ObjectId::<ApubPerson>::from(self.object)
          .dereference(context)
          .await?;
        let community_id = community.id;
        let mut pool = context.pool();
        let conn = &mut get_conn(&mut pool).await?;
        let action = conn
          .transaction::<Vec<Modlog>, LemmyError, _>(async |conn| {
            let _locked = community_table::table
              .find(community_id)
              .for_update()
              .first::<Community>(conn)
              .await?;
            let (community, fresh_type) =
              Community::get_by_collection_url(&mut conn.into(), &target).await?;
            if community.id != community_id
              || !matches!(fresh_type, CollectionType::Moderators)
              || community.local && community.origin_local_site_id != Some(local_site_id)
            {
              return Err(LemmyErrorType::SiteMismatch.into());
            }
            check_community_deleted_removed(&community)?;
            check_community_not_banned(&mut conn.into(), local_site_id, community.id).await?;
            if community.local {
              let actor_view =
                lock_local_user_by_person(&mut conn.into(), actor.id, local_site_id).await?;
              if let Some(actor_view) = &actor_view {
                check_local_user_banned_or_deleted(actor_view)?;
              }
              let moderators =
                CommunityModeratorView::for_community(&mut conn.into(), community.id).await?;
              let target_is_mod = moderators
                .iter()
                .any(|moderator| moderator.moderator.id == remove_mod.id);
              if target_is_mod
                && moderators.len() == 1
                && !actor_view.is_some_and(|actor| actor.local_user.admin)
              {
                return Err(LemmyErrorType::CannotLeaveMod.into());
              }
              LocalUser::is_higher_mod_or_admin_check(
                &mut conn.into(),
                community.id,
                actor.id,
                vec![remove_mod.id],
              )
              .await?;
            }
            let form = CommunityModeratorForm::new(community.id, remove_mod.id);
            CommunityActions::leave(&mut conn.into(), &form).await?;
            let form = ModlogInsertForm::mod_add_to_community(
              actor.id,
              community.id,
              remove_mod.id,
              false,
            );
            Modlog::create(&mut conn.into(), &[form]).await
          })
          .await?;
        notify_mod_action(action, context);
      }
      CollectionType::Featured => {
        let post = ObjectId::<ApubPost>::from(self.object)
          .dereference(context)
          .await?;
        let community_id = community.id;
        let mut pool = context.pool();
        let conn = &mut get_conn(&mut pool).await?;
        let action = conn
          .transaction::<Vec<Modlog>, LemmyError, _>(async |conn| {
            let _locked = community_table::table
              .find(community_id)
              .for_update()
              .first::<Community>(conn)
              .await?;
            let (community, fresh_type) =
              Community::get_by_collection_url(&mut conn.into(), &target).await?;
            if community.id != community_id
              || !matches!(fresh_type, CollectionType::Featured)
              || community.local && community.origin_local_site_id != Some(local_site_id)
            {
              return Err(LemmyErrorType::SiteMismatch.into());
            }
            check_community_deleted_removed(&community)?;
            check_community_not_banned(&mut conn.into(), local_site_id, community.id).await?;
            if post.community_id != community.id {
              return Err(UntranslatedError::InvalidCommunity.into());
            }
            let form = PostUpdateForm {
              featured_community: Some(false),
              ..Default::default()
            };
            Post::update(&mut conn.into(), post.id, &form).await?;
            let form = ModlogInsertForm::mod_feature_post_community(actor.id, &post, false);
            Modlog::create(&mut conn.into(), &[form]).await
          })
          .await?;
        notify_mod_action(action, context);
      }
    }
    Ok(())
  }
}
