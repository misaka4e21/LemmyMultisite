use crate::source::email_verification::{EmailVerification, EmailVerificationForm};
use diesel::{
  ExpressionMethods, JoinOnDsl, QueryDsl, SelectableHelper,
  dsl::{IntervalDsl, insert_into},
};
use diesel_async::RunQueryDsl;
use lemmy_db_schema_file::{
  newtypes::{LocalSiteId, LocalUserId},
  schema::{email_verification, local_user},
};
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  utils::now,
};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

impl EmailVerification {
  pub async fn create(pool: &mut DbPool<'_>, form: &EmailVerificationForm) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    insert_into(email_verification::table)
      .values(form)
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn read_for_token(pool: &mut DbPool<'_>, token: &str) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    email_verification::table
      .filter(email_verification::verification_token.eq(token))
      .filter(email_verification::published_at.gt(now() - 7.days()))
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn read_for_token_for_site(
    pool: &mut DbPool<'_>,
    token: &str,
    local_site_id: LocalSiteId,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    email_verification::table
      .inner_join(local_user::table.on(local_user::id.eq(email_verification::local_user_id)))
      .filter(email_verification::verification_token.eq(token))
      .filter(email_verification::published_at.gt(now() - 7.days()))
      .filter(local_user::local_site_id.eq(local_site_id))
      .select(Self::as_select())
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
  pub async fn delete_old_tokens_for_local_user(
    pool: &mut DbPool<'_>,
    local_user_id_: LocalUserId,
  ) -> LemmyResult<usize> {
    let conn = &mut get_conn(pool).await?;
    diesel::delete(
      email_verification::table.filter(email_verification::local_user_id.eq(local_user_id_)),
    )
    .execute(conn)
    .await
    .with_lemmy_type(LemmyErrorType::Deleted)
  }
}
