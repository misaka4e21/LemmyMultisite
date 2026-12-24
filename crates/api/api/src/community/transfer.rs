use actix_web::web::{Data, Json};
use diesel::QueryDsl;
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_api_utils::{
  context::LemmyContext,
  notify::notify_mod_action,
  utils::{check_community_global_mod_action, is_top_mod, read_locked_local_user_view},
};
use lemmy_db_schema::{
  impls::presence::community_site_exists,
  source::{
    community::{Community, CommunityActions, CommunityModeratorForm},
    modlog::{Modlog, ModlogInsertForm},
  },
};
use lemmy_db_schema_file::schema::community as community_table;
use lemmy_db_views_community::{
  CommunityView,
  api::{GetCommunityResponse, TransferCommunity},
};
use lemmy_db_views_community_moderator::CommunityModeratorView;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_diesel_utils::connection::get_conn;
use lemmy_utils::error::{LemmyError, LemmyErrorExt, LemmyErrorType, LemmyResult};

// TODO: we don't do anything for federation here, it should be updated the next time the community
//       gets fetched. i hope we can get rid of the community creator role soon.

pub async fn transfer_community(
  Json(data): Json<TransferCommunity>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<GetCommunityResponse>> {
  let community_id = data.community_id;
  let tx_data = data.clone();
  let actor_local_user_id = local_user_view.local_user.id;
  let pool = &mut context.pool();
  let conn = &mut get_conn(pool).await?;
  let action = conn
    .transaction::<Vec<Modlog>, LemmyError, _>(async |conn| {
      let community = community_table::table
        .find(community_id)
        .for_update()
        .first::<Community>(conn)
        .await
        .with_lemmy_type(LemmyErrorType::NotFound)?;
      let actor = read_locked_local_user_view(conn, actor_local_user_id).await?;
      let local_site_id = actor.local_user.local_site_id;
      if !community_site_exists(&mut conn.into(), local_site_id, community.id).await? {
        return Err(LemmyErrorType::NotFound.into());
      }
      check_community_global_mod_action(&actor, &community, false, &mut conn.into()).await?;

      let mut community_mods =
        CommunityModeratorView::for_community(&mut conn.into(), community.id).await?;
      let is_owning_site_admin = actor.local_user.admin
        && community.origin_local_site_id == Some(local_site_id);
      if !(is_top_mod(&actor, &community_mods).is_ok() || is_owning_site_admin) {
        return Err(LemmyErrorType::NotAnAdmin.into());
      }

      // Reorder the freshly loaded list so concurrent role changes cannot be restored from a stale
      // snapshot.
      let creator_index = community_mods
        .iter()
        .position(|r| r.moderator.id == tx_data.person_id)
        .ok_or(LemmyErrorType::NotFound)?;
      let creator_person = community_mods.remove(creator_index);
      community_mods.insert(0, creator_person);

      CommunityActions::delete_mods_for_community(&mut conn.into(), community_id).await?;

      // TODO: this should probably be a bulk operation
      // Re-add the mods, in the new order
      for cmod in &community_mods {
        let community_moderator_form =
          CommunityModeratorForm::new(cmod.community.id, cmod.moderator.id);

        CommunityActions::join(&mut conn.into(), &community_moderator_form).await?;
      }

      // Mod tables
      let form = ModlogInsertForm::mod_transfer_community(
        actor.person.id,
        tx_data.community_id,
        tx_data.person_id,
      );
      Modlog::create(&mut conn.into(), &[form]).await
    })
    .await?;
  notify_mod_action(action, &context);

  let community_id = data.community_id;
  let community_view = CommunityView::read(
    &mut context.pool(),
    community_id,
    Some(&local_user_view.local_user),
    false,
    local_user_view.local_user.local_site_id,
  )
  .await?;

  let community_id = data.community_id;
  let moderators = CommunityModeratorView::for_community(&mut context.pool(), community_id).await?;

  // Return the jwt
  Ok(Json(GetCommunityResponse {
    community_view,
    site: None,
    moderators,
    discussion_languages: vec![],
  }))
}
