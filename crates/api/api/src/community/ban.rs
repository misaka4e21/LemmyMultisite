use activitypub_federation::config::Data;
use actix_web::web::Json;
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl};
use diesel_async::{AsyncConnection, RunQueryDsl};
use lemmy_api_utils::{
  context::LemmyContext,
  notify::notify_mod_action,
  send_activity::{ActivityChannel, SendActivityData},
  utils::{
    check_community_global_mod_action, check_expire_time, read_locked_local_user_view,
    remove_or_restore_user_data_in_community,
  },
};
use lemmy_db_schema::{
  source::{
    community::{Community, CommunityActions, CommunityPersonBanForm},
    local_user::LocalUser,
    modlog::{Modlog, ModlogInsertForm},
  },
  traits::{Bannable, Followable},
};
use lemmy_db_schema_file::{
  enums::ModlogKind,
  newtypes::{CommunityId, ModlogId},
  schema::{community as community_table, community_actions, modlog},
};
use lemmy_db_views_community::api::BanFromCommunity;
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_person::{PersonView, api::PersonResponse};
use lemmy_diesel_utils::connection::get_conn;
use lemmy_utils::{
  error::{LemmyError, LemmyErrorExt, LemmyErrorType, LemmyResult},
  spawn_try_task,
  utils::validation::is_valid_body_field,
};

pub async fn ban_from_community(
  Json(data): Json<BanFromCommunity>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<PersonResponse>> {
  let banned_person_id = data.person_id;
  let expires_at = check_expire_time(data.expires_at)?;
  let local_instance_id = local_user_view.person.instance_id;
  let pool = &mut context.pool();
  let conn = &mut get_conn(pool).await?;
  let tx_data = data.clone();
  let actor_local_user_id = local_user_view.local_user.id;
  let (action, actor) = conn
    .transaction::<(Vec<Modlog>, LocalUserView), LemmyError, _>(async |conn| {
      let community = community_table::table
        .find(tx_data.community_id)
        .for_update()
        .first::<Community>(conn)
        .await
        .with_lemmy_type(LemmyErrorType::NotFound)?;
      let actor = read_locked_local_user_view(conn, actor_local_user_id).await?;
      check_community_global_mod_action(&actor, &community, false, &mut conn.into()).await?;
      LocalUser::is_higher_mod_or_admin_check(
        &mut conn.into(),
        tx_data.community_id,
        actor.person.id,
        vec![tx_data.person_id],
      )
      .await?;
      is_valid_body_field(&tx_data.reason, false)?;

      let community_user_ban_form = CommunityPersonBanForm {
        ban_expires_at: Some(expires_at),
        ..CommunityPersonBanForm::new(tx_data.community_id, tx_data.person_id)
      };
      if tx_data.ban {
        CommunityActions::ban(&mut conn.into(), &community_user_ban_form).await?;

        // Also unsubscribe them from the community, if they are subscribed
        CommunityActions::unfollow(&mut conn.into(), banned_person_id, tx_data.community_id)
          .await
          .ok();
      } else {
        CommunityActions::unban(&mut conn.into(), &community_user_ban_form).await?;
      }

      // Mod tables - create ban entry first so bulk actions can reference it as parent
      let form = ModlogInsertForm::mod_ban_from_community(
        actor.person.id,
        tx_data.community_id,
        tx_data.person_id,
        tx_data.ban,
        expires_at,
        &tx_data.reason,
      );
      let action = Modlog::create(&mut conn.into(), &[form]).await?;

      Ok((action, actor))
    })
    .await?;
  notify_mod_action(action.clone(), &context);
  let my_person_id = actor.person.id;

  // Remove/Restore their data in background if that's desired
  // Cant do this inside transaction because `conn` cannot be passed into spawn_try_task.
  if data.remove_or_restore_data.unwrap_or(false) {
    let remove_data = data.ban;
    let reason = data.reason.clone();
    let ban_id = action
      .as_slice()
      .first()
      .ok_or(LemmyErrorType::NotFound)?
      .id;
    let community_id = data.community_id;
    let context = context.clone();
    spawn_try_task(async move {
      let pool = &mut context.pool();
      let conn = &mut get_conn(pool).await?;
      conn
        .transaction::<(), LemmyError, _>(async |conn| {
          let _locked: CommunityId = community_table::table
            .find(community_id)
            .select(community_table::id)
            .for_update()
            .first(conn)
            .await?;
          let latest_ban: Option<ModlogId> = modlog::table
            .filter(modlog::target_community_id.eq(Some(community_id)))
            .filter(modlog::target_person_id.eq(Some(banned_person_id)))
            .filter(modlog::kind.eq(ModlogKind::ModBanFromCommunity))
            .order((modlog::published_at.desc(), modlog::id.desc()))
            .select(modlog::id)
            .first(conn)
            .await
            .optional()?;
          if latest_ban != Some(ban_id) {
            return Ok(());
          }
          let currently_banned: bool = diesel::select(diesel::dsl::exists(
            community_actions::table
              .find((banned_person_id, community_id))
              .filter(community_actions::received_ban_at.is_not_null()),
          ))
          .get_result(conn)
          .await?;
          if currently_banned != remove_data {
            return Ok(());
          }
          remove_or_restore_user_data_in_community(
            community_id,
            my_person_id,
            banned_person_id,
            remove_data,
            &reason,
            ban_id,
            &mut conn.into(),
          )
          .await
        })
        .await
    });
  }

  let person_view = PersonView::read(
    &mut context.pool(),
    data.person_id,
    Some(my_person_id),
    local_instance_id,
    true,
  )
  .await?;

  ActivityChannel::submit_activity(
    SendActivityData::BanFromCommunity {
      moderator: actor.person,
      community_id: data.community_id,
      target: person_view.person.clone(),
      data: data.clone(),
    },
    &context,
  )?;

  Ok(Json(PersonResponse { person_view }))
}
