use super::check_community_content_fetchable;
use crate::protocol::collections::url_collection::UrlCollection;
use activitypub_federation::{config::Data, traits::Object};
use actix_web::{HttpRequest, HttpResponse, web};
use lemmy_api_utils::context::LemmyContext;
use lemmy_apub_objects::{objects::post::ApubPost, utils::functions::context_url};
use lemmy_db_schema::source::{community::Community, post::Post};
use lemmy_db_schema_file::newtypes::PostId;
use lemmy_diesel_utils::traits::Crud;
use lemmy_utils::{
  FEDERATION_CONTEXT,
  error::{LemmyErrorType, LemmyResult},
};
use serde::Deserialize;

#[derive(Deserialize)]
pub(crate) struct PostQuery {
  post_id: String,
}

async fn get_post(
  info: web::Path<PostQuery>,
  context: &Data<LemmyContext>,
  request: &HttpRequest,
) -> LemmyResult<ApubPost> {
  let id = PostId(info.post_id.parse::<i32>()?);
  // Can't use PostView here because it excludes deleted/removed/local-only items
  let post: ApubPost = Post::read(&mut context.pool(), id).await?.into();
  // AP routes are unauthenticated; never expose a post that hasn't been published yet.
  if post.scheduled_publish_time_at.is_some() {
    return Err(LemmyErrorType::NotFound.into());
  }
  let community = Community::read(&mut context.pool(), post.community_id).await?;

  check_community_content_fetchable(&community, request, context).await?;

  Ok(post)
}

/// Return the ActivityPub json representation of a local post over HTTP.
pub(crate) async fn get_apub_post(
  info: web::Path<PostQuery>,
  context: Data<LemmyContext>,
  request: HttpRequest,
) -> LemmyResult<HttpResponse> {
  let post = get_post(info, &context, &request).await?;
  post.http_response(&FEDERATION_CONTEXT, &context).await
}

pub(crate) async fn get_apub_post_context(
  info: web::Path<PostQuery>,
  context: Data<LemmyContext>,
  request: HttpRequest,
) -> LemmyResult<HttpResponse> {
  let post = get_post(info, &context, &request).await?;
  if !post.local {
    return Err(LemmyErrorType::NotFound.into());
  }
  UrlCollection::new_response(&post, context_url(&post.ap_id), &context).await
}

#[cfg(test)]
#[expect(clippy::expect_used)]
mod tests {
  use super::*;
  use actix_web::test::TestRequest;
  use chrono::{Days, Utc};
  use lemmy_api_utils::send_activity::SendActivityData;
  use lemmy_apub_activities::match_outgoing_activities;
  use lemmy_db_schema::{
    source::{
      activity::SentActivity,
      community::{CommunityInsertForm, CommunityUpdateForm},
      person::{Person, PersonActions, PersonFollowerForm, PersonInsertForm},
      post::{PostInsertForm, PostUpdateForm},
    },
    test_data::TestData,
    traits::Followable,
  };
  use lemmy_diesel_utils::traits::Crud;
  use serial_test::serial;

  #[tokio::test]
  #[serial]
  async fn old_public_activity_is_hidden_after_login_becomes_required() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let data = TestData::create(&mut base.pool()).await?;
    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let community = Community::create(
      &mut context.pool(),
      &CommunityInsertForm {
        local: Some(true),
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(
          data.instance.id,
          "activity_transition".into(),
          "pubkey".into(),
        )
      },
    )
    .await?;
    let post = Post::create(
      &mut context.pool(),
      &PostInsertForm {
        origin_local_site_id: Some(data.local_site.id),
        ..PostInsertForm::new("transition".into(), data.person.id, community.id)
      },
    )
    .await?;
    match_outgoing_activities(SendActivityData::CreatePost(post), &context).await?;
    let queued = SentActivity::list_for_site(&mut context.pool(), data.local_site.id).await?;
    let create = queued
      .iter()
      .find(|a| a.data.get("type").and_then(|v| v.as_str()) == Some("Create"))
      .ok_or(LemmyErrorType::NotFound)?;
    let id = create
      .ap_id
      .inner()
      .path_segments()
      .and_then(|mut segments| segments.next_back())
      .ok_or(LemmyErrorType::NotFound)?
      .to_string();
    let path = || {
      web::Path::from(super::super::ActivityQuery {
        type_: "create".into(),
        id: id.clone(),
      })
    };
    assert_eq!(
      super::super::get_activity(path(), context.clone())
        .await?
        .status(),
      200
    );
    Community::update(
      &mut context.pool(),
      community.id,
      &CommunityUpdateForm {
        require_login: Some(true),
        ..Default::default()
      },
    )
    .await?;
    assert_eq!(
      super::super::get_activity(path(), context.clone())
        .await?
        .status(),
      403
    );
    Community::delete(&mut context.pool(), community.id).await?;
    data.delete(&mut context.pool()).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn login_required_post_is_not_sent_to_author_followers() -> LemmyResult<()> {
    let base = LemmyContext::init_test_context().await;
    let data = TestData::create(&mut base.pool()).await?;
    let context = LemmyContext::with_test_tenant(&base, data.local_site.id).await?;
    let community = Community::create(
      &mut context.pool(),
      &CommunityInsertForm {
        local: Some(true),
        require_login: Some(true),
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(data.instance.id, "restricted_send".into(), "pubkey".into())
      },
    )
    .await?;
    let follower = Person::create(
      &mut context.pool(),
      &PersonInsertForm {
        local: Some(false),
        ..PersonInsertForm::test_form(data.instance.id, "author_follower")
      },
    )
    .await?;
    PersonActions::follow(
      &mut context.pool(),
      &PersonFollowerForm::new(data.person.id, follower.id, false),
    )
    .await?;
    let post = Post::create(
      &mut context.pool(),
      &PostInsertForm {
        origin_local_site_id: Some(data.local_site.id),
        ..PostInsertForm::new("restricted".into(), data.person.id, community.id)
      },
    )
    .await?;

    match_outgoing_activities(SendActivityData::CreatePost(post), &context).await?;
    let queued = SentActivity::list_for_site(&mut context.pool(), data.local_site.id).await?;
    assert!(!queued.is_empty());
    assert!(queued.iter().all(|activity| activity.sensitive));
    assert!(queued.iter().all(|activity| {
      !activity
        .send_inboxes
        .contains(&Some(follower.inbox_url.clone()))
    }));
    assert!(
      queued
        .iter()
        .any(|activity| activity.send_community_followers_of == Some(community.id))
    );

    Community::delete(&mut context.pool(), community.id).await?;
    data.delete(&mut context.pool()).await?;
    Ok(())
  }

  #[tokio::test]
  #[serial]
  async fn test_get_apub_scheduled_then_published() -> LemmyResult<()> {
    let context = LemmyContext::init_test_context().await;
    let data = TestData::create(&mut context.pool()).await?;
    let context = LemmyContext::with_test_tenant(&context, data.local_site.id).await?;

    let community = Community::create(
      &mut context.pool(),
      &CommunityInsertForm {
        origin_local_site_id: Some(data.local_site.id),
        ..CommunityInsertForm::new(data.instance.id, "apost_sched".into(), "pubkey".into())
      },
    )
    .await?;

    let future_time = Utc::now().checked_add_days(Days::new(1)).expect("future");
    let post = Post::create(
      &mut context.pool(),
      &PostInsertForm {
        scheduled_publish_time_at: Some(future_time),
        origin_local_site_id: Some(data.local_site.id),
        ..PostInsertForm::new("scheduled".into(), data.person.id, community.id)
      },
    )
    .await?;

    let post_id = post.id.0.to_string();
    let request = TestRequest::default().to_http_request();

    // Scheduled post must not be exposed via ActivityPub
    let info = web::Path::from(PostQuery {
      post_id: post_id.clone(),
    });
    let result = get_post(info, &context, &request).await;
    assert!(result.is_err());

    // Context route must also return 404 for a scheduled post
    let info = web::Path::from(PostQuery {
      post_id: post_id.clone(),
    });
    let result = get_apub_post_context(info, context.clone(), request.clone()).await;
    assert!(result.is_err());

    // Update post to be published (clear scheduled_publish_time_at)
    Post::update(
      &mut context.pool(),
      post.id,
      &PostUpdateForm {
        scheduled_publish_time_at: Some(None),
        ..Default::default()
      },
    )
    .await?;

    // Published post must be accessible via ActivityPub
    let info = web::Path::from(PostQuery {
      post_id: post_id.clone(),
    });
    let result = get_post(info, &context, &request).await;
    assert!(result.is_ok());

    // Context route must also work after publishing
    let info = web::Path::from(PostQuery { post_id });
    let result = get_apub_post_context(info, context.clone(), request).await;
    assert!(result.is_ok());

    data.delete(&mut context.pool()).await?;
    Ok(())
  }
}
