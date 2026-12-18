use crate::source::removed_site::{RemovedSite, RemovedSiteInsertForm};
use diesel::{ExpressionMethods, OptionalExtension, QueryDsl, dsl::insert_into};
use diesel_async::RunQueryDsl;
use lemmy_db_schema_file::schema::removed_site;
use lemmy_diesel_utils::connection::{DbPool, get_conn};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

impl RemovedSite {
  pub async fn create(pool: &mut DbPool<'_>, form: &RemovedSiteInsertForm) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    insert_into(removed_site::table)
      .values(form)
      .on_conflict(removed_site::hostname)
      .do_update()
      .set(removed_site::removed_at.eq(form.removed_at))
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn read_by_hostname(
    pool: &mut DbPool<'_>,
    hostname: &str,
  ) -> LemmyResult<Option<Self>> {
    let conn = &mut get_conn(pool).await?;
    removed_site::table
      .filter(removed_site::hostname.eq(hostname))
      .first(conn)
      .await
      .optional()
      .with_lemmy_type(LemmyErrorType::NotFound)
  }

  pub async fn list_all(pool: &mut DbPool<'_>) -> LemmyResult<Vec<Self>> {
    let conn = &mut get_conn(pool).await?;
    removed_site::table
      .order_by(removed_site::removed_at.desc())
      .load(conn)
      .await
      .map_err(Into::into)
  }
}
