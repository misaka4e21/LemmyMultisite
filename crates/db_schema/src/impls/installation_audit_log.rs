use crate::{
  source::{
    installation_admin::InstallationAdmin,
    installation_audit_log::{
      InstallationAuditLog, InstallationAuditLogInsertForm, installation_audit_log_keys,
    },
  },
  utils::limit_fetch,
};
use diesel::{QueryDsl, SelectableHelper, dsl::insert_into};
use diesel_async::{RunQueryDsl, pg::AsyncPgConnection};
use i_love_jesus::SortDirection;
use lemmy_db_schema_file::schema::installation_audit_log;
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  pagination::{
    CursorData, PagedResponse, PaginationCursor, PaginationCursorConversion, paginate_response,
  },
};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

impl InstallationAuditLog {
  pub async fn create(
    pool: &mut DbPool<'_>,
    form: &InstallationAuditLogInsertForm,
  ) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    Self::create_in_conn(conn, form).await
  }

  pub async fn create_in_conn(
    conn: &mut AsyncPgConnection,
    form: &InstallationAuditLogInsertForm,
  ) -> LemmyResult<Self> {
    insert_into(installation_audit_log::table)
      .values(form)
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn read(pool: &mut DbPool<'_>, id: i32) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    installation_audit_log::table
      .find(id)
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
}

pub async fn record_installation_admin_action(
  pool: &mut DbPool<'_>,
  admin: &InstallationAdmin,
  action: &str,
  target_kind: &str,
  target_id: Option<&str>,
  details: serde_json::Value,
) -> LemmyResult<InstallationAuditLog> {
  let conn = &mut get_conn(pool).await?;
  record_installation_admin_action_in_conn(conn, admin, action, target_kind, target_id, details)
    .await
}

pub async fn record_installation_admin_action_in_conn(
  conn: &mut AsyncPgConnection,
  admin: &InstallationAdmin,
  action: &str,
  target_kind: &str,
  target_id: Option<&str>,
  details: serde_json::Value,
) -> LemmyResult<InstallationAuditLog> {
  InstallationAuditLog::create_in_conn(
    conn,
    &InstallationAuditLogInsertForm {
      admin_id: Some(admin.id),
      admin_username: admin.username.clone(),
      action: action.to_string(),
      target_kind: target_kind.to_string(),
      target_id: target_id.map(ToString::to_string),
      details,
    },
  )
  .await
}

impl PaginationCursorConversion for InstallationAuditLog {
  type PaginatedType = InstallationAuditLog;

  fn to_cursor(&self) -> CursorData {
    CursorData::new_id(self.id)
  }

  async fn from_cursor(
    cursor: CursorData,
    pool: &mut DbPool<'_>,
  ) -> LemmyResult<Self::PaginatedType> {
    InstallationAuditLog::read(pool, cursor.id()?).await
  }
}

#[derive(Default)]
pub struct InstallationAuditLogQuery {
  pub page_cursor: Option<PaginationCursor>,
  pub limit: Option<i64>,
}

impl InstallationAuditLogQuery {
  pub async fn list(
    self,
    pool: &mut DbPool<'_>,
  ) -> LemmyResult<PagedResponse<InstallationAuditLog>> {
    let limit = limit_fetch(self.limit, None)?;
    let query = installation_audit_log::table
      .select(InstallationAuditLog::as_select())
      .limit(limit)
      .into_boxed();
    let paginated_query =
      InstallationAuditLog::paginate(query, &self.page_cursor, SortDirection::Desc, pool)
        .await?
        .then_order_by(installation_audit_log_keys::created_at)
        .then_order_by(installation_audit_log_keys::id);
    let conn = &mut get_conn(pool).await?;
    let res = paginated_query
      .load::<InstallationAuditLog>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)?;
    paginate_response(res, limit, self.page_cursor)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use lemmy_diesel_utils::connection::build_db_pool_for_tests;
  use serde_json::json;
  use serial_test::serial;
  use uuid::Uuid;

  #[tokio::test]
  #[serial]
  async fn audit_log_orders_and_paginates() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let suffix = Uuid::new_v4().simple().to_string();
    let admin =
      InstallationAdmin::create(pool, &format!("audit_admin_{suffix}"), "valid-password").await?;
    let first = record_installation_admin_action(
      pool,
      &admin,
      "test.first",
      "site",
      Some("1"),
      json!({"step": 1}),
    )
    .await?;
    record_installation_admin_action(pool, &admin, "test.second", "site", Some("1"), json!({}))
      .await?;

    let page = InstallationAuditLogQuery {
      page_cursor: None,
      limit: Some(1),
    }
    .list(pool)
    .await?;
    assert_eq!(page.items.len(), 1);
    assert!(page.next_page.is_some());
    assert_eq!(page.items[0].action, "test.second");
    let next = InstallationAuditLogQuery {
      page_cursor: page.next_page,
      limit: Some(1),
    }
    .list(pool)
    .await?;
    assert_eq!(next.items.len(), 1);
    assert_eq!(next.items[0].id, first.id);

    InstallationAdmin::delete(pool, admin.id).await?;
    assert!(
      InstallationAuditLog::read(pool, first.id)
        .await?
        .admin_id
        .is_none()
    );
    Ok(())
  }
}
