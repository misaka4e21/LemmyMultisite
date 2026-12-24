use actix_web::web::{Data, Json};
use diesel_async::AsyncConnection;
use lemmy_api_utils::{
  context::LemmyContext,
  notify::notify_mod_action,
  utils::{is_admin, lock_local_user_rows},
};
use lemmy_db_schema::source::{
  local_user::{LocalUser, LocalUserUpdateForm},
  modlog::{Modlog, ModlogInsertForm},
};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_person::{
  PersonView,
  api::{AddAdmin, AddAdminResponse},
};
use lemmy_diesel_utils::connection::get_conn;
use lemmy_utils::error::{LemmyError, LemmyErrorType, LemmyResult};

pub async fn add_admin(
  Json(data): Json<AddAdmin>,
  context: Data<LemmyContext>,
  local_user_view: LocalUserView,
) -> LemmyResult<Json<AddAdminResponse>> {
  let actor_local_user_id = local_user_view.local_user.id;
  let site_id = local_user_view.local_user.local_site_id;
  let target_local_user_id = LocalUserView::read_person_for_site(
    &mut context.pool(),
    data.person_id,
    site_id,
  )
  .await?
  .local_user
  .id;
  let tx_data = data.clone();
  let pool = &mut context.pool();
  let conn = &mut get_conn(pool).await?;
  let (action, actor) = conn
    .transaction::<(Vec<Modlog>, LocalUserView), LemmyError, _>(async |conn| {
      lock_local_user_rows(conn, vec![actor_local_user_id, target_local_user_id]).await?;
      let actor = LocalUserView::read(&mut conn.into(), actor_local_user_id).await?;
      let target = LocalUserView::read(&mut conn.into(), target_local_user_id).await?;
      if actor.local_user.local_site_id != site_id || target.local_user.local_site_id != site_id {
        return Err(LemmyErrorType::SiteMismatch.into());
      }
      is_admin(&actor)?;
      LocalUser::is_higher_admin_check(
        &mut conn.into(),
        actor.person.id,
        vec![target.person.id],
      )
      .await?;
      if !tx_data.added {
        let admins = PersonView::list_admins(
          None,
          actor.person.instance_id,
          &mut conn.into(),
        )
        .await?;
        if admins.len() == 1 {
          return Err(LemmyErrorType::CannotLeaveAdmin.into());
        }
      }
      LocalUser::update_for_site(
        &mut conn.into(),
        target.local_user.id,
        site_id,
        &LocalUserUpdateForm {
          admin: Some(tx_data.added),
          ..Default::default()
        },
      )
      .await?;
      let form = ModlogInsertForm::admin_add(&actor.person, target.person.id, tx_data.added);
      let action = Modlog::create(&mut conn.into(), &[form]).await?;
      Ok((action, actor))
    })
    .await?;
  notify_mod_action(action, &context);

  let admins = PersonView::list_admins(
    Some(actor.person.id),
    actor.person.instance_id,
    &mut context.pool(),
  )
  .await?;

  Ok(Json(AddAdminResponse { admins }))
}
