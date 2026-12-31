use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use axum::Router;
use lemonfiber_adapter_kit::testing::unborne;
use lemonfiber_contract::adapter::{about_path, ready_path, About};
use lemonfiber_fixtures::http::{Answer, Fake};
use lemonfiber_ports::http::{Method, Response};
use serde_json::json;
use tower::ServiceExt as _;

use super::{about, kit, ADDRESS, ANSWERED_WITHIN, CHANGING, DIGEST, RELEASE, UPSTREAM};
use crate::ombi::testing::{body, kept, ombi_in, paths, JELLYFIN_ID};

const READING: [&str; 22] = [
    "may_ask",
    "end_sessions",
    "owner_due",
    "owned",
    "follow_arrivals",
    "initialized",
    "answers",
    "requests",
    "member_for",
    "requesting",
    "telling",
    "fulfilment_targets",
    "fulfilment_target_filing",
    "test_fulfilment_target",
    "media_server_link",
    "minted_as",
    "asking",
    "left",
    "reachable",
    "route_out",
    "search",
    "detail",
];

const ONE_LINK: [&str; 7] = [
    "/api/v1/Jellyfin/users",
    "/api/v1/Settings/UserManagement",
    "/api/v1/Identity/Users",
    "/api/v1/Settings/UserManagement",
    "/api/v1/Job/jellyfinuserimporter",
    "/api/v1/Settings/UserManagement",
    "/api/v1/Settings/UserManagement",
];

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
    assert_eq!(said.speaks, ["request.intake@1.4"]);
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

/// The media servers the manifest says the household may sign in through are the ones the
/// adapter signs it in through by a name and a password.
#[test]
fn the_manifest_names_the_media_servers_the_adapter_signs_a_household_in_through() {
    let manifest: toml::Table = include_str!("../../plugin.toml")
        .parse()
        .unwrap_or_default();
    let through: Vec<&str> = manifest
        .get("service")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|service| service.get("signs_in_through"))
        .filter_map(toml::Value::as_array)
        .flatten()
        .filter_map(toml::Value::as_str)
        .collect();
    assert_eq!(through, [crate::ombi::JELLYFIN]);
}

/// **It answers every operation it says it offers, and refuses the others whatever is asked.**
#[tokio::test]
async fn it_answers_every_operation_it_says_it_offers_and_no_other() {
    let kept = kept();
    let ombi = Arc::new(ombi_in(&Fake::silent(), &kept));
    assert_eq!(
        unborne(&kit(a_key(), ombi), &[]).await,
        Vec::<String>::new()
    );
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

/// **A refusal keeps its reason though its operation runs on a task of its own**, in an operation
/// a secret may cross in: one in the adapter's own words, and one of several parts of them.
#[tokio::test]
async fn a_refusal_from_the_task_an_operation_runs_on_carries_its_reason() {
    let key = a_key();
    for (operation, body, why) in [
        (
            "set_route_out",
            json!({"route": {"proxy": null, "carried": ["two words"], "direct": []}}),
            "a host the route names is not one Ombi can be told",
        ),
        (
            "configure_identity",
            json!({"source": {
                "protocol": "plex", "at": "http://plex:32400", "credential": null,
                "members_sign_in": true
            }}),
            "it signs a household in through Jellyfin alone",
        ),
    ] {
        let at = format!("/lemonfiber/request.intake/v1/{operation}");
        let (_, said) = answered("POST", &at, Some(&key), &body.to_string()).await;
        let refusal: serde_json::Value = serde_json::from_slice(&said).unwrap_or_default();
        assert_eq!(
            refusal.get("detail").and_then(serde_json::Value::as_str),
            Some(why),
            "{operation}: {refusal}"
        );
    }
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

#[test]
fn every_operation_is_held_to_change_or_only_to_read() {
    let declared: BTreeSet<&str> = lemonfiber_contract::capabilities::request::intake::capability()
        .operations
        .iter()
        .map(|operation| operation.name)
        .collect();
    let changing = BTreeSet::from(CHANGING);
    let reading = BTreeSet::from(READING);
    assert_eq!(changing.len(), CHANGING.len());
    assert_eq!(reading.len(), READING.len());
    assert!(changing.is_disjoint(&reading));
    assert_eq!(
        changing.union(&reading).copied().collect::<BTreeSet<_>>(),
        declared
    );
}

/// An Ombi whose import job takes `lasting` and then fails, answering everything else at
/// once.
fn importing_for(lasting: Duration) -> Arc<Fake> {
    Fake::handing(move |request| {
        Box::pin(async move {
            let (status, body) = if request.url.ends_with("/Job/jellyfinuserimporter") {
                tokio::time::sleep(lasting).await;
                (500, String::new())
            } else if request.url.ends_with("/Jellyfin/users") {
                (
                    200,
                    json!([{"id": JELLYFIN_ID, "username": "Member"}]).to_string(),
                )
            } else if request.url.ends_with("/Identity/Users") {
                (200, "[]".to_owned())
            } else if request.method == Method::Post {
                (200, "true".to_owned())
            } else {
                (200, "{}".to_owned())
            };
            Ok(Response {
                status,
                headers: Vec::new(),
                body,
            })
        })
    })
}

/// The contract served from an Ombi asked over `fake`, one kit for every call.
fn served_from(fake: &Arc<Fake>) -> Router {
    let kept = kept();
    kit(a_key(), Arc::new(ombi_in(fake, &kept))).router()
}

/// `link_members` asked of `router` for the member Jellyfin holds.
async fn linked(router: Router) -> StatusCode {
    let request = Request::builder()
        .method("POST")
        .uri("/lemonfiber/request.intake/v1/link_members")
        .header(header::AUTHORIZATION, format!("Bearer {}", a_key()))
        .body(Body::from(json!({ "members": [JELLYFIN_ID] }).to_string()));
    let Ok(request) = request else {
        return StatusCode::IM_A_TEAPOT;
    };
    let Ok(response) = router.oneshot(request).await;
    response.status()
}

#[tokio::test(start_paused = true)]
async fn a_changing_operation_waits_for_the_one_before_it_to_end() {
    let lasting = Duration::from_secs(5);
    let fake = importing_for(lasting);
    let router = served_from(&fake);
    let started = tokio::time::Instant::now();
    let (first, second) = tokio::join!(linked(router.clone()), linked(router));
    assert_eq!(started.elapsed(), lasting * 2);
    assert_eq!(
        (first, second),
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::INTERNAL_SERVER_ERROR
        )
    );
    assert_eq!(paths(&fake), [ONE_LINK, ONE_LINK].concat());
}

#[tokio::test(start_paused = true)]
async fn a_changing_operation_refused_while_it_waits_is_never_run() {
    let fake = importing_for(ANSWERED_WITHIN * 2);
    let router = served_from(&fake);
    let (first, second) = tokio::join!(linked(router.clone()), linked(router));
    assert_eq!(
        (first, second),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            StatusCode::SERVICE_UNAVAILABLE
        )
    );
    tokio::time::sleep(ANSWERED_WITHIN * 2).await;
    assert_eq!(paths(&fake), ONE_LINK);
}

#[tokio::test(start_paused = true)]
async fn the_import_is_closed_after_its_caller_was_answered_ombi_not_answering() {
    let fake = importing_for(ANSWERED_WITHIN * 2);
    assert_eq!(
        linked(served_from(&fake)).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(paths(&fake).len(), 5);
    tokio::time::sleep(ANSWERED_WITHIN * 2).await;
    assert_eq!(paths(&fake), ONE_LINK);
    assert_eq!(
        body(&fake, 6),
        json!({"importJellyfinUsers": false, "bannedJellyfinUserIds": [JELLYFIN_ID]})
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
