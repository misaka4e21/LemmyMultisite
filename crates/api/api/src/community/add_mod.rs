use activitypub_federation::config::Data;
use actix_web::web::Json;
use diesel::QueryDsl;
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_api_utils::{
  context::LemmyContext,
  notify::notify_mod_action,
  send_activity::{ActivityChannel, SendActivityData},
  utils::{check_community_global_mod_action, read_locked_local_user_view},
};
use lemmy_db_schema::source::{
  community::{Community, CommunityActions, CommunityModeratorForm},
  local_user::LocalUser,
  modlog::{Modlog, ModlogInsertForm},
  person::Person,
};
use lemmy_db_schema_file::{enums::CommunityFollowerState, schema::community as community_table};
use lemmy_db_views_community::api::{AddModToCommunity, AddModToCommunityResponse};
use lemmy_db_views_community_moderator::CommunityModeratorView;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::{connection::get_conn, traits::Crud};
use lemmy_utils::error::{LemmyError, LemmyErrorExt, LemmyErrorType, LemmyResult};

pub async fn add_mod_to_community(
  Json(data): Json<AddModToCommunity>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<AddModToCommunityResponse>> {
  let pool = &mut context.pool();
  let conn = &mut get_conn(pool).await?;
  let tx_data = data.clone();
  let actor_local_user_id = local_user_view.local_user.id;
  let (action, actor, accept_follow) = conn
    .transaction::<
      (Vec<Modlog>, LocalUserView, Option<SendActivityData>),
      LemmyError,
      _,
    >(async |conn| {
      let community = community_table::table
        .find(tx_data.community_id)
        .for_update()
        .first::<Community>(conn)
        .await
        .with_lemmy_type(LemmyErrorType::NotFound)?;
      let actor = read_locked_local_user_view(conn, actor_local_user_id).await?;
      check_community_global_mod_action(&actor, &community, false, &mut conn.into()).await?;

      // Revalidate hierarchy and the last-moderator invariant under the community lock. This must
      // also apply when adding a mod so lower mods cannot re-order higher ones.
      LocalUser::is_higher_mod_or_admin_check(
        &mut conn.into(),
        community.id,
        actor.person.id,
        vec![tx_data.person_id],
      )
      .await?;
      if !tx_data.added {
        let mods = CommunityModeratorView::for_community(&mut conn.into(), community.id).await?;
        if !actor.local_user.admin && mods.len() == 1 {
          return Err(LemmyErrorType::CannotLeaveMod.into());
        }
      }
      if actor.local_user.admin && !community.local {
        CommunityModeratorView::check_is_community_moderator(
          &mut conn.into(),
          community.id,
          actor.person.id,
        )
        .await?;
      }

      let mut accept_follow: Option<SendActivityData> = None;
      // Update in local database
      let community_moderator_form =
        CommunityModeratorForm::new(tx_data.community_id, tx_data.person_id);
      if tx_data.added {
        CommunityActions::join(&mut conn.into(), &community_moderator_form).await?;

        // If it's a private community and there is open follow request from the new mod,
        // auto-approve it
        if community.requires_follower_approval() {
          let actions =
            CommunityActions::read(&mut conn.into(), tx_data.community_id, tx_data.person_id)
              .await?;
          if actions.follow_state == Some(CommunityFollowerState::ApprovalRequired) {
            CommunityActions::approve_private_community_follower(
              &mut conn.into(),
              community.id,
              tx_data.person_id,
              local_user_view.person.id,
              CommunityFollowerState::Accepted,
            )
            .await?;

            // For remote new mod, the accept needs to be sent out over federation
            let new_mod = Person::read(&mut conn.into(), tx_data.person_id).await?;
            if !new_mod.local {
              accept_follow = Some(SendActivityData::PrivateCommunityAcceptFollower {
                community_id: community.id,
                person_id: new_mod.id,
                follow_activity_id: actions.follow_activity_id,
                moderator: actor.person.clone(),
              });
            }
          }
        }
      } else {
        CommunityActions::leave(&mut conn.into(), &community_moderator_form).await?;
      }

      // Mod tables
      let form = ModlogInsertForm::mod_add_to_community(
        actor.person.id,
        tx_data.community_id,
        tx_data.person_id,
        tx_data.added,
      );
      let action = Modlog::create(&mut conn.into(), &[form]).await?;
      Ok((action, actor, accept_follow))
    })
    .await?;
  notify_mod_action(action.clone(), &context);

  if let Some(accept_follow) = accept_follow {
    ActivityChannel::submit_activity(accept_follow, &context)?;
  }

  // Note: in case a remote mod is added, this returns the old moderators list, it will only get
  //       updated once we receive an activity from the community (like `Announce/Add/Moderator`)
  let community_id = data.community_id;
  let moderators = CommunityModeratorView::for_community(&mut context.pool(), community_id).await?;

  ActivityChannel::submit_activity(
    SendActivityData::AddModToCommunity {
      moderator: actor.person,
      community_id: data.community_id,
      target: data.person_id,
      added: data.added,
    },
    &context,
  )?;

  Ok(Json(AddModToCommunityResponse { moderators }))
}
