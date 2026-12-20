use actix_web::web::{Data, Json, Query};
use lemmy_api_utils::{
  context::LemmyContext, tenant::TenantContext, utils::check_private_instance,
};
use lemmy_db_views_local_user::LocalUserView;
use lemmy_db_views_site::{FederatedInstanceView, SiteView, api::GetFederatedInstances};
use lemmy_diesel_utils::pagination::PagedResponse;
use lemmy_utils::error::LemmyResult;

pub async fn get_federated_instances(
  Query(data): Query<GetFederatedInstances>,
  context: Data<LemmyContext>,
  local_user_view: Option<LocalUserView>,
  tenant: TenantContext,
) -> LemmyResult<Json<PagedResponse<FederatedInstanceView>>> {
  let SiteView { local_site, .. } = tenant.site_view.clone();
  check_private_instance(&local_user_view, &local_site)?;

  let federated_instances =
    FederatedInstanceView::list(&mut context.pool(), data, local_site.id).await?;

  // Return the jwt
  Ok(Json(federated_instances))
}

#[cfg(test)]
mod tests {
  use super::get_federated_instances;
  use crate::site::oauth_tenant_tests::site_context;
  use actix_web::web::Query;
  use chrono::Utc;
  use diesel::{ExpressionMethods, QueryDsl};
  use diesel_async::RunQueryDsl;
  use lemmy_api_utils::context::LemmyContext;
  use lemmy_db_schema::{
    source::{
      federation_queue_state::FederationQueueState,
      installation_instance_denylist::{
        InstallationInstanceDenylist, InstallationInstanceDenylistInsertForm,
      },
      instance::Instance,
    },
    test_data::TestData,
  };
  use lemmy_db_views_site::api::{GetFederatedInstances, GetFederatedInstancesKind};
  use lemmy_db_schema_file::schema::federation_queue_state;
  use lemmy_diesel_utils::connection::get_conn;
  use lemmy_utils::error::LemmyResult;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn public_federated_instances_omit_installation_and_queue_state() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let pool = &mut base.pool();
    let data = TestData::create(pool).await?;
    let (context, tenant) = site_context(&base, data.local_site.id).await?;
    let web_context = actix_web::web::Data::new(context.app_data().clone());

    let domain = format!(
      "federated-public-{}.test",
      Utc::now().timestamp_nanos_opt().unwrap_or_default()
    );
    let external = Instance::read_or_create(pool, &domain).await?;
    FederationQueueState::upsert(
      pool,
      &FederationQueueState {
        instance_id: external.id,
        last_successful_id: None,
        last_successful_published_time_at: None,
        fail_count: 4,
        last_retry_at: None,
        local_site_id: data.local_site.id,
      },
    )
    .await?;
    let denied = InstallationInstanceDenylist::create(
      pool,
      &InstallationInstanceDenylistInsertForm {
        domain: domain.clone(),
        reason: "installation secret".into(),
        expires_at: None,
        created_by: None,
      },
    )
    .await?;

    let response = get_federated_instances(
      Query(GetFederatedInstances {
        kind: GetFederatedInstancesKind::All,
        ..Default::default()
      }),
      web_context.clone(),
      None,
      tenant.clone(),
    )
    .await?;
    let value = serde_json::to_value(&response.0)?;
    let items = value["items"]
      .as_array()
      .expect("federated instance response must contain items");
    assert!(!items.is_empty());
    for item in items {
      assert!(item.get("installation_denied").is_none());
      assert!(item.get("queue_state").is_none());
    }

    let blocked = get_federated_instances(
      Query(GetFederatedInstances {
        kind: GetFederatedInstancesKind::Blocked,
        ..Default::default()
      }),
      web_context,
      None,
      tenant,
    )
    .await?;
    assert!(
      !blocked
        .0
        .items
        .iter()
        .any(|view| view.instance.id == external.id)
    );

    InstallationInstanceDenylist::delete(pool, denied.id).await?;
    {
      let conn = &mut get_conn(pool).await?;
      diesel::delete(
        federation_queue_state::table
          .filter(federation_queue_state::instance_id.eq(external.id)),
      )
      .execute(conn)
      .await?;
    }
    Instance::delete(pool, external.id).await?;
    data.delete(pool).await
  }
}
