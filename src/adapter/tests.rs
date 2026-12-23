use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use lemonfiber_contract::adapter::{about_path, ready_path, About};
use lemonfiber_fixtures::http::{Answer, Fake};
use tower::ServiceExt as _;

use super::{about, kit, ADDRESS, ANSWERED_WITHIN, DIGEST, RELEASE, UPSTREAM};
use crate::ombi::testing::{kept, ombi_in};

fn a_key() -> String {
    ('e'..='t').collect()
}

async fn answered_by(
    fake: &Arc<Fake>,
    method: &str,
    path: &str,
    key: Option<&str>,
    body: &str,
) -> (StatusCode, Vec<u8>) {
    let mut request = Request::builder().method(method).uri(path);
    if let Some(key) = key {
        request = request.header(header::AUTHORIZATION, format!("Bearer {key}"));
    }
    let Ok(request) = request.body(Body::from(body.to_owned())) else {
        return (StatusCode::IM_A_TEAPOT, Vec::new());
    };
    let kept = kept();
    let ombi = Arc::new(ombi_in(fake, &kept));
    let Ok(response) = kit(a_key(), ombi).router().oneshot(request).await;
    let status = response.status();
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .map(|bytes| bytes.to_vec())
        .unwrap_or_default();
    (status, bytes)
}

async fn answered(
    method: &str,
    path: &str,
    key: Option<&str>,
    body: &str,
) -> (StatusCode, Vec<u8>) {
    answered_by(&Fake::silent(), method, path, key, body).await
}

#[test]
fn it_speaks_the_request_contract_and_names_the_release_its_recordings_were_taken_from() {
    let said = about();
    assert_eq!(said.speaks, ["request.intake@1"]);
    assert_eq!(said.upstream, UPSTREAM);
    assert_eq!(
        said.releases
            .iter()
            .map(|release| (release.version.as_str(), release.digest.as_str()))
            .collect::<Vec<_>>(),
        [(RELEASE, DIGEST)]
    );
}

#[test]
fn the_release_it_names_is_the_upstream_release_the_pinned_image_is_built_on() {
    let manifest: toml::Table = include_str!("../../plugin.toml")
        .parse()
        .unwrap_or_default();
    let built_on = manifest
        .get("service")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .find(|service| service.get("id").and_then(toml::Value::as_str) == Some("ombi"))
        .and_then(|service| service.get("built_on"))
        .and_then(|built_on| built_on.get("release"))
        .and_then(toml::Value::as_str);
    assert_eq!(built_on, Some(RELEASE));
}

#[tokio::test]
async fn about_is_answered_under_the_plugin_s_key() {
    let key = a_key();
    let (status, body) = answered("GET", &about_path(), Some(&key), "").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(serde_json::from_slice::<About>(&body).ok(), Some(about()));
}

#[tokio::test]
async fn nothing_is_answered_without_the_key_or_under_another() {
    let operation = "/lemonfiber/request.intake/v1/initialized";
    for key in [None, Some("not-the-plugin-s-key")] {
        assert_eq!(
            answered("POST", operation, key, "{}").await.0,
            StatusCode::UNAUTHORIZED
        );
        assert_eq!(
            answered("GET", &about_path(), key, "").await.0,
            StatusCode::UNAUTHORIZED
        );
    }
}

#[tokio::test]
async fn an_unreachable_ombi_is_answered_as_the_refusal_the_contract_declares() {
    let key = a_key();
    let (status, body) = answered(
        "POST",
        "/lemonfiber/request.intake/v1/initialized",
        Some(&key),
        "{}",
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let refusal: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
    assert_eq!(
        refusal.and_then(|refusal| refusal.get("type").cloned()),
        Some(serde_json::json!("unavailable"))
    );
}

#[tokio::test(start_paused = true)]
async fn an_operation_ombi_does_not_end_in_time_is_answered_as_ombi_not_answering() {
    let key = a_key();
    let started = tokio::time::Instant::now();
    let (status, body) = answered_by(
        &Fake::hanging(),
        "POST",
        "/lemonfiber/request.intake/v1/link_members",
        Some(&key),
        r#"{"members":["a7f3"]}"#,
    )
    .await;
    assert_eq!(started.elapsed(), ANSWERED_WITHIN);
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let refusal: Option<serde_json::Value> = serde_json::from_slice(&body).ok();
    assert_eq!(
        refusal.and_then(|refusal| refusal.get("type").cloned()),
        Some(serde_json::json!("unavailable"))
    );
}

#[test]
fn every_operation_is_answered_before_the_contract_stops_waiting() {
    let operations = lemonfiber_contract::capabilities::request::intake::capability().operations;
    assert!(!operations.is_empty(), "the contract declared no operation");
    let late: Vec<&str> = operations
        .iter()
        .filter(|operation| operation.bounds.deadline <= ANSWERED_WITHIN)
        .map(|operation| operation.name)
        .collect();
    assert!(
        late.is_empty(),
        "answered no sooner than the contract stops waiting: {late:?}"
    );
}

#[tokio::test]
async fn an_operation_is_answered_from_what_ombi_says() {
    let key = a_key();
    let fake = Fake::always(Answer::reply(
        200,
        r#"{"enable":true,"servers":[{"ip":"jellyfin","port":8096}]}"#,
    ));
    let (status, body) = answered_by(
        &fake,
        "POST",
        "/lemonfiber/request.intake/v1/initialized",
        Some(&key),
        "{}",
    )
    .await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"true".as_slice())
    );
}

#[tokio::test]
async fn a_capability_it_does_not_speak_is_refused_as_unknown() {
    let key = a_key();
    let (status, _) = answered(
        "POST",
        "/lemonfiber/download.usenet/v1/transfers",
        Some(&key),
        "{}",
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn it_is_ready_while_ombi_answers_its_status() {
    let key = a_key();
    let up = Fake::always(Answer::reply(200, "200"));
    let (status, body) = answered_by(&up, "GET", &ready_path(), Some(&key), "").await;
    assert_eq!(
        (status, body.as_slice()),
        (StatusCode::OK, b"true".as_slice())
    );
    assert!(up
        .requests()
        .iter()
        .all(|asked| asked.url == format!("{ADDRESS}/api/v1/Status")));
    for down in [Fake::silent(), Fake::always(Answer::reply(503, ""))] {
        let (status, body) = answered_by(&down, "GET", &ready_path(), Some(&key), "").await;
        assert_eq!(
            (status, body.as_slice()),
            (StatusCode::OK, b"false".as_slice())
        );
    }
}
