use std::sync::Arc;

use lemonfiber_adapter_kit::credential::Holding;
use lemonfiber_fixtures::http::Fake;
use lemonfiber_fixtures::support::FixedRandom;
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Arrivals, Failure, Requests};
use serde_json::json;

use super::testing::{kept, scripted, BASE, KEY};
use super::{said_why, Ombi, MINTED_AS};

struct Nothing;

impl Holding for Nothing {
    fn key(&self) -> Result<String, String> {
        Err("upstream.json could not be read: not found".to_owned())
    }
}

#[tokio::test]
async fn every_keyed_call_carries_the_key_and_acts_as_the_adapters_own_administrator() {
    let (ombi, http, _kept) = scripted(vec![(200, "{}")]);
    assert!(Requests::answers(&ombi).await.is_ok());
    assert!(http.requests().first().is_some_and(|one| one
        .headers
        .contains(&("ApiKey".to_owned(), KEY.to_owned()))
        && one
            .headers
            .contains(&("UserName".to_owned(), "lemonfiber".to_owned()))
        && one.url == format!("{BASE}/api/v1/Settings/UserManagement")
        && one.body.is_none()));
}

#[tokio::test]
async fn a_body_is_said_to_be_json() {
    let (ombi, http, _kept) = scripted(vec![(200, "true")]);
    assert!(ombi.written(Method::Post, "/x", &json!({})).await.is_ok());
    assert!(http.requests().first().is_some_and(|one| one
        .headers
        .contains(&("Content-Type".to_owned(), "application/json".to_owned()))
        && one.body.as_deref() == Some("{}")));
}

#[tokio::test]
async fn without_a_key_nothing_is_asked_and_the_refusal_says_why() {
    let http = Fake::silent();
    let held = kept();
    let ombi = Ombi::new(
        http.clone(),
        BASE,
        Arc::new(Nothing),
        held.path(),
        Arc::new(FixedRandom(None)),
    );
    let refused = Requests::answers(&ombi).await;
    assert!(matches!(&refused, Err(Failure::Refused { detail, .. })
        if detail == "this adapter holds no key for Ombi: upstream.json could not be read: not found"));
    assert!(http.requests().is_empty());
}

#[tokio::test]
async fn it_answers_while_its_status_answers_without_a_key() {
    let (ombi, http, _kept) = scripted(vec![(200, "{}"), (503, "")]);
    assert!(ombi.answers().await);
    assert!(!ombi.answers().await);
    assert!(http
        .requests()
        .iter()
        .all(|one| one.headers.is_empty() && one.url == format!("{BASE}/api/v1/Status")));
}

#[tokio::test]
async fn what_ombi_did_not_take_is_refused_in_its_own_words() {
    let (ombi, _http, _kept) = scripted(vec![
        (200, "false"),
        (
            200,
            r#"{"result":false,"errorMessage":"Request does not exist","message":""}"#,
        ),
        (
            200,
            r#"{"successful":false,"errors":["The email address is not a valid format"]}"#,
        ),
        (200, r#"{"result":false}"#),
        (200, r#"{"result":true}"#),
        (200, ""),
        (500, "it broke"),
    ]);
    let mut said = Vec::new();
    for _ in 0..7 {
        said.push(match ombi.written(Method::Post, "/x", &json!({})).await {
            Ok(()) => "taken".to_owned(),
            Err(Failure::Refused { detail, .. }) => detail,
            Err(other) => format!("{other:?}"),
        });
    }
    assert_eq!(
        said.get(..6),
        Some(
            [
                "Ombi did not take what it was sent",
                "Request does not exist",
                "The email address is not a valid format",
                "Ombi refused it without saying why",
                "taken",
                "taken",
            ]
            .map(str::to_owned)
            .as_slice()
        )
    );
    assert!(said.get(6).is_some_and(|last| last != "taken"));
}

#[test]
fn every_reason_ombi_gives_is_kept() {
    assert_eq!(
        said_why(&json!({"errorMessage": "one", "message": "two", "errors": ["three", ""]})),
        "one; two; three"
    );
}

#[tokio::test]
async fn the_key_it_mints_at_jellyfin_is_filed_as_ombi() {
    let (ombi, http, _kept) = scripted(Vec::new());
    assert_eq!(
        Requests::minted_as(&ombi).await.ok().as_deref(),
        Some(MINTED_AS)
    );
    assert!(http.requests().is_empty());
}

#[tokio::test]
async fn it_says_that_it_ends_no_session_and_asks_ombi_nothing() {
    let (ombi, http, _kept) = scripted(Vec::new());
    assert!(matches!(
        ombi.end_sessions().await,
        Err(Failure::Unsupported { detail, .. }) if detail.contains("stays signed in")
    ));
    assert!(http.requests().is_empty());
}

#[tokio::test]
async fn following_what_arrives_switches_nothing_on_and_asks_ombi_nothing() {
    let (ombi, http, _kept) = scripted(Vec::new());
    let arrivals = ombi.follow_arrivals(&[], &["another".to_owned()]).await;
    assert_eq!(arrivals.ok(), Some(Arrivals::default()));
    assert!(http.requests().is_empty());
}
