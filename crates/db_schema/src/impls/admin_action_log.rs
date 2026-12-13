use crate::{
  source::admin_action_log::{AdminActionLog, AdminActionLogInsertForm, admin_action_log_keys},
  utils::limit_fetch,
};
use diesel::{ExpressionMethods, QueryDsl, SelectableHelper, dsl::insert_into};
use diesel_async::{RunQueryDsl, pg::AsyncPgConnection};
use i_love_jesus::SortDirection;
use lemmy_db_schema_file::{
  PersonId, enums::AdminActionKind, newtypes::LocalSiteId, schema::admin_action_log,
};
use lemmy_diesel_utils::{
  connection::{DbPool, get_conn},
  pagination::{
    CursorData, PagedResponse, PaginationCursor, PaginationCursorConversion, paginate_response,
  },
};
use lemmy_utils::error::{LemmyErrorExt, LemmyErrorType, LemmyResult};

impl AdminActionLog {
  pub async fn create_in_conn(
    conn: &mut AsyncPgConnection,
    form: &AdminActionLogInsertForm<'_>,
  ) -> LemmyResult<Self> {
    insert_into(admin_action_log::table)
      .values(form)
      .get_result(conn)
      .await
      .with_lemmy_type(LemmyErrorType::CouldntCreate)
  }

  pub async fn read(pool: &mut DbPool<'_>, id: i32) -> LemmyResult<Self> {
    let conn = &mut get_conn(pool).await?;
    admin_action_log::table
      .find(id)
      .first(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)
  }
}

impl PaginationCursorConversion for AdminActionLog {
  type PaginatedType = AdminActionLog;

  fn to_cursor(&self) -> CursorData {
    CursorData::new_id(self.id)
  }

  async fn from_cursor(
    cursor: CursorData,
    pool: &mut DbPool<'_>,
  ) -> LemmyResult<Self::PaginatedType> {
    AdminActionLog::read(pool, cursor.id()?).await
  }
}

#[derive(Default)]
pub struct AdminActionLogQuery {
  pub local_site_id: LocalSiteId,
  pub target_person_id: Option<PersonId>,
  pub action: Option<AdminActionKind>,
  pub page_cursor: Option<PaginationCursor>,
  pub limit: Option<i64>,
}

impl AdminActionLogQuery {
  pub async fn list(self, pool: &mut DbPool<'_>) -> LemmyResult<PagedResponse<AdminActionLog>> {
    let limit = limit_fetch(self.limit, None)?;
    let mut query = admin_action_log::table
      .select(AdminActionLog::as_select())
      .limit(limit)
      .into_boxed();

    query = query.filter(admin_action_log::local_site_id.eq(self.local_site_id));
    if let Some(target_person_id) = self.target_person_id {
      query = query.filter(admin_action_log::target_person_id.eq(target_person_id));
    }
    if let Some(action) = self.action {
      query = query.filter(admin_action_log::action.eq(action));
    }

    let paginated_query =
      AdminActionLog::paginate(query, &self.page_cursor, SortDirection::Desc, pool)
        .await?
        .then_order_by(admin_action_log_keys::created_at)
        .then_order_by(admin_action_log_keys::id);

    let conn = &mut get_conn(pool).await?;
    let res = paginated_query
      .load::<AdminActionLog>(conn)
      .await
      .with_lemmy_type(LemmyErrorType::NotFound)?;
    paginate_response(res, limit, self.page_cursor)
  }
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::{
    source::person::{Person, PersonInsertForm},
    test_data::TestData,
  };
  use lemmy_db_schema_file::enums::AdminActionKind;
  use lemmy_diesel_utils::{connection::build_db_pool_for_tests, traits::Crud};
  use lemmy_utils::error::LemmyResult;
  use pretty_assertions::assert_eq;
  use serde_json::json;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn audit_log_filters_and_survives_target_deletion() -> LemmyResult<()> {
    let pool = &build_db_pool_for_tests();
    let pool = &mut pool.into();
    let data = TestData::create(pool).await?;
    let target = Person::create(
      pool,
      &PersonInsertForm::test_form(data.instance.id, "audit_target"),
    )
    .await?;

    let form = AdminActionLogInsertForm {
      local_site_id: data.local_site.id,
      actor_person_id: Some(data.person.id),
      actor_name: &data.person.name,
      target_person_id: Some(target.id),
      target_name: Some(&target.name),
      action: AdminActionKind::LogoutUser,
      reason: Some("test"),
      ip_address: Some("203.0.113.7/32".parse()?),
      details: json!({ "source": "test" }),
    };
    let conn = &mut get_conn(pool).await?;
    let log = AdminActionLog::create_in_conn(conn, &form).await?;

    let result = AdminActionLogQuery {
      local_site_id: data.local_site.id,
      target_person_id: Some(target.id),
      action: Some(AdminActionKind::LogoutUser),
      ..Default::default()
    }
    .list(pool)
    .await?;
    assert_eq!(1, result.items.len());
    assert_eq!(Some(target.name.clone()), result.items[0].target_name);

    Person::delete(pool, target.id).await?;
    let after = AdminActionLog::read(pool, log.id).await?;
    assert_eq!(None, after.target_person_id);
    assert_eq!(Some(target.name), after.target_name);

    data.delete(pool).await
  }
}
