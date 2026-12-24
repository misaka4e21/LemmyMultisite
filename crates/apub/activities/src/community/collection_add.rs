use crate::{
  activity_lists::AnnouncableActivities,
  community::send_activity_in_community,
  generate_activity_id,
  protocol::community::{collection_add::CollectionAdd, collection_remove::CollectionRemove},
};
use activitypub_federation::{
  config::Data,
  fetch::object_id::ObjectId,
  kinds::activity::AddType,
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
    functions::{generate_to, verify_mod_action, verify_visibility},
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
    person::Person,
    post::{Post, PostUpdateForm},
  },
};
use lemmy_db_schema_file::{PersonId, newtypes::CommunityId, schema::community as community_table};
use lemmy_diesel_utils::{connection::get_conn, traits::Crud};
use lemmy_utils::error::{LemmyError, LemmyErrorType, LemmyResult, UntranslatedError};
use url::Url;

impl CollectionAdd {
  async fn send_add_mod(
    community: &ApubCommunity,
    added_mod: &ApubPerson,
    actor: &ApubPerson,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<()> {
    let id = generate_activity_id(AddType::Add, context)?;
    let add = CollectionAdd {
      actor: actor.id().clone().into(),
      to: generate_to(community)?,
      object: added_mod.id().clone(),
      target: generate_moderators_url(&community.ap_id)?.into(),
      cc: vec![community.id().clone()],
      kind: AddType::Add,
      id: id.clone(),
      audience: Some(community.ap_id.clone().into()),
    };

    let activity = AnnouncableActivities::CollectionAdd(add);
    let inboxes = ActivitySendTargets::to_inbox(added_mod.shared_inbox_or_inbox());
    send_activity_in_community(activity, actor, community, inboxes, true, context).await
  }

  async fn send_add_featured_post(
    community: &ApubCommunity,
    featured_post: &ApubPost,
    actor: &ApubPerson,
    context: &Data<LemmyContext>,
  ) -> LemmyResult<()> {
    let id = generate_activity_id(AddType::Add, context)?;
    let add = CollectionAdd {
      actor: actor.id().clone().into(),
      to: generate_to(community)?,
      object: featured_post.ap_id.clone().into(),
      target: generate_featured_url(&community.ap_id)?.into(),
      cc: vec![community.id().clone()],
      kind: AddType::Add,
      id: id.clone(),
      audience: Some(community.ap_id.clone().into()),
    };
    let activity = AnnouncableActivities::CollectionAdd(add);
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
impl Activity for CollectionAdd {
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
    verify_mod_action(&self.actor, &self.object, &community, context).await?;
    check_community_deleted_removed(&community)?;
    Ok(())
  }

  async fn receive(self, context: &Data<Self::DataType>) -> LemmyResult<()> {
    let target = self.target.clone().into();
    let (community, collection_type) =
      Community::get_by_collection_url(&mut context.pool(), &target).await?;
    let actor = self.actor.dereference(context).await?;
    let local_site_id = context.site_view()?.local_site.id;

    match collection_type {
      CollectionType::Moderators => {
        let new_mod = ObjectId::<ApubPerson>::from(self.object)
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
              if let Some(actor_view) =
                lock_local_user_by_person(&mut conn.into(), actor.id, local_site_id).await?
              {
                check_local_user_banned_or_deleted(&actor_view)?;
              }
              LocalUser::is_higher_mod_or_admin_check(
                &mut conn.into(),
                community.id,
                actor.id,
                vec![new_mod.id],
              )
              .await?;
            }
            let moderated_communities =
              CommunityActions::get_person_moderated_communities(&mut conn.into(), new_mod.id)
                .await?;
            if moderated_communities.contains(&community.id) {
              return Ok(Vec::new());
            }
            let form = CommunityModeratorForm::new(community.id, new_mod.id);
            CommunityActions::join(&mut conn.into(), &form).await?;
            let form =
              ModlogInsertForm::mod_add_to_community(actor.id, community.id, new_mod.id, true);
            Modlog::create(&mut conn.into(), &[form]).await
          })
          .await?;
        if !action.is_empty() {
          notify_mod_action(action, context);
        }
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
              featured_community: Some(true),
              ..Default::default()
            };
            Post::update(&mut conn.into(), post.id, &form).await?;
            let form = ModlogInsertForm::mod_feature_post_community(actor.id, &post, true);
            Modlog::create(&mut conn.into(), &[form]).await
          })
          .await?;
        notify_mod_action(action, context);
      }
    }
    Ok(())
  }
}

pub(crate) async fn send_add_mod_to_community(
  actor: Person,
  community_id: CommunityId,
  updated_mod_id: PersonId,
  added: bool,
  context: Data<LemmyContext>,
) -> LemmyResult<()> {
  let actor: ApubPerson = actor.into();
  let community: ApubCommunity = Community::read(&mut context.pool(), community_id)
    .await?
    .into();
  let updated_mod: ApubPerson = Person::read(&mut context.pool(), updated_mod_id)
    .await?
    .into();
  if added {
    CollectionAdd::send_add_mod(&community, &updated_mod, &actor, &context).await
  } else {
    CollectionRemove::send_remove_mod(&community, &updated_mod, &actor, &context).await
  }
}

pub(crate) async fn send_feature_post(
  post: Post,
  actor: Person,
  featured: bool,
  context: Data<LemmyContext>,
) -> LemmyResult<()> {
  let actor: ApubPerson = actor.into();
  let post: ApubPost = post.into();
  let community = Community::read(&mut context.pool(), post.community_id)
    .await?
    .into();
  if featured {
    CollectionAdd::send_add_featured_post(&community, &post, &actor, &context).await
  } else {
    CollectionRemove::send_remove_featured_post(&community, &post, &actor, &context).await
  }
}
