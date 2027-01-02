use std::sync::Arc;

use lemonfiber_fixtures::http::{Answer, Fake};
use lemonfiber_fixtures::scratch::Scratch;
use lemonfiber_ports::http::{Method, Response};
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{Asked, Failure, MediaStatus, Searching, Wish};
use serde_json::{json, Value};

use super::super::testing::{kept, ombi_in, paths, scripted, sent, MEMBER};
use super::super::{Ombi, ACTING_AS, TELEVISION};
use super::{read, Unfiled, UNSENT};

/// What Ombi's error middleware answers where a write met a database in use.
const LOCKED: &str = r#"{"error":"SQLite Error 5: 'database is locked'."}"#;

const FILM_ALREADY: &str = r#"{"result":false,"message":null,"isError":true,"errorMessage":"\"A Film\" has already been requested","errorCode":"AlreadyRequested","requestId":0}"#;

const SERIES_ALREADY: &str = r#"{"result":false,"message":null,"isError":true,"errorMessage":"We already have episodes requested from series A Series","errorCode":null,"requestId":0}"#;

const TOOK: &str = r#"{"result":true,"message":null,"isError":false,"errorMessage":null,"errorCode":null,"requestId":0}"#;

/// What Ombi answers for a series its sender failed to send: no reason given.
const WORDLESS: &str = r#"{"result":false,"message":null,"isError":false,"errorMessage":null,"errorCode":null,"requestId":21}"#;

const MONITORED: &str = r#"{"result":false,"message":"Movie is already monitored","isError":true,"errorMessage":"Movie is already monitored","errorCode":null,"requestId":0}"#;

const UNDATED: &str = "0001-01-01T00:00:00Z";

const DATED: &str = "2027-01-01T12:00:00Z";

/// A day after any run of these tests, as a request made since the ask is dated.
const SINCE: &str = "2999-01-01T00:00:00Z";

const BEFORE: &str = "2020-01-01T00:00:00Z";

const OTHER: &str = "0c9f6f0e-1111-4222-8333-944445555666";

const RETRIES: &str = "/api/v1/RequestRetry";

const FILMS: &str = "/api/v1/Request/movie";

const SERIES: &str = "/api/v1/Request/tv";

const ASK_SERIES: &str = "/api/v2/Requests/tv";

const APPROVE: &str = "/api/v1/Request/movie/approve";

const SEND_FILM: &str = "/api/v2/Requests/reprocess/1/12/false";

const SEND_SERIES: &str = "/api/v2/Requests/reprocess/0/21/false";

fn film() -> Wish {
    Wish {
        id: "603".to_owned(),
        kind: Kind::Movies,
        seasons: Vec::new(),
    }
}

fn series(seasons: &[u32]) -> Wish {
    Wish {
        id: "1399".to_owned(),
        kind: Kind::Tv,
        seasons: seasons.to_vec(),
    }
}

/// `base` with the fields of `over` in place of its own.
fn with(mut base: Value, over: &Value) -> Value {
    if let (Some(fields), Some(more)) = (base.as_object_mut(), over.as_object()) {
        fields.extend(more.clone());
    }
    base
}

/// The film Ombi saved for [`MEMBER`], approved and never sent, but for `over`.
fn saved_film(over: &Value) -> Value {
    with(
        json!({
            "id": 12, "theMovieDbId": 603, "approved": true, "markedAsApproved": UNDATED,
            "available": false, "denied": null, "requestedDate": SINCE,
            "requestedUser": {"id": MEMBER, "userType": 5, "userName": "member"},
        }),
        over,
    )
}

fn films(over: &Value) -> String {
    json!([
        {"id": 4, "theMovieDbId": 9},
        saved_film(over)
    ])
    .to_string()
}

/// The seasons Ombi saved for [`MEMBER`], approved, but for `over`.
fn saved_series(over: &Value) -> String {
    let child = with(
        json!({
            "id": 21, "approved": true, "markedAsApproved": UNDATED, "available": false,
            "denied": null, "requestedDate": SINCE,
            "requestedUser": {"id": MEMBER, "userType": 5, "userName": "member"},
            "seasonRequests": [{"seasonNumber": 1, "episodes": [{"available": false}]}],
        }),
        over,
    );
    json!([
        {"externalProviderId": 5, "childRequests": [{"id": 3, "approved": true}]},
        {"externalProviderId": 1399, "childRequests": [child]},
    ])
    .to_string()
}

fn queue(id: i64, kind: u8) -> String {
    json!([{"failedId": 1, "requestId": id, "type": kind, "retryCount": 0}]).to_string()
}

const fn came(request: i64, waiting: bool) -> Asked {
    Asked { request, waiting }
}

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

fn locked() -> String {
    "HTTP 500: SQLite Error 5: 'database is locked'.".to_owned()
}

/// What Ombi answers the search for the series' seasons.
const KNOWN: &str = r#"{"id": 1399, "approved": true, "requested": true, "seasonRequests": [
    {"seasonNumber": 1, "episodes": [{"episodeNumber": 1, "approved": true, "requested": true}]},
    {"seasonNumber": 2, "episodes": [{"episodeNumber": 1}]}]}"#;

#[tokio::test]
async fn a_film_saved_and_never_sent_is_sent_by_the_call_that_dates_its_approval() {
    let films = films(&json!({}));
    let (ombi, http, _kept) = scripted(vec![
        (500, LOCKED),
        (200, films.as_str()),
        (200, "[]"),
        (200, TOOK),
    ]);
    assert_eq!(
        ombi.ask(Some(MEMBER), &film()).await.ok(),
        Some(came(12, false))
    );
    assert_eq!(paths(&http), [FILMS, FILMS, RETRIES, APPROVE]);
    assert_eq!(
        sent(&http).pop(),
        Some((
            Method::Post,
            APPROVE.to_owned(),
            Some(json!({"id": 12, "is4K": false}).to_string())
        ))
    );
}

#[tokio::test]
async fn a_film_ombi_began_to_send_as_the_ask_failed_is_only_sent() {
    let dated = films(&json!({"markedAsApproved": DATED}));
    let (ombi, http, _kept) = scripted(vec![
        (500, LOCKED),
        (200, dated.as_str()),
        (200, "[]"),
        (200, MONITORED),
    ]);
    assert_eq!(
        ombi.ask(Some(MEMBER), &film()).await.ok(),
        Some(came(12, false))
    );
    assert_eq!(paths(&http), [FILMS, FILMS, RETRIES, SEND_FILM]);
    assert_eq!(
        sent(&http).pop(),
        Some((Method::Post, SEND_FILM.to_owned(), None))
    );
}

#[tokio::test]
async fn what_ombi_sends_again_by_itself_is_left_to_its_queue() {
    let (dated, held) = (films(&json!({"markedAsApproved": DATED})), queue(12, 1));
    let (ombi, http, _kept) = scripted(vec![
        (500, LOCKED),
        (200, dated.as_str()),
        (200, held.as_str()),
    ]);
    assert_eq!(
        ombi.ask(Some(MEMBER), &film()).await.ok(),
        Some(came(12, false))
    );
    assert_eq!(paths(&http), [FILMS, FILMS, RETRIES]);
}

#[tokio::test]
async fn a_request_that_waits_for_approval_is_said_to_wait_and_is_never_approved() {
    let waiting = films(&json!({"approved": false}));
    let children = saved_series(&json!({"approved": false}));
    let (ombi, http, _kept) = scripted(vec![
        (500, LOCKED),
        (200, waiting.as_str()),
        (500, LOCKED),
        (200, children.as_str()),
    ]);
    assert_eq!(
        ombi.ask(Some(MEMBER), &film()).await.ok(),
        Some(came(12, true))
    );
    assert_eq!(
        ombi.ask(Some(MEMBER), &series(&[])).await.ok(),
        Some(came(21 + TELEVISION, true))
    );
    assert_eq!(paths(&http), [FILMS, FILMS, ASK_SERIES, SERIES]);
}

#[tokio::test]
async fn a_failure_stands_where_no_request_of_the_one_asking_was_saved_by_the_ask() {
    for over in [
        json!({"theMovieDbId": 604}),
        json!({"denied": true}),
        json!({"available": true}),
        json!({"requestedUser": {"id": OTHER}}),
        json!({"requestedUser": null}),
        json!({"markedAsApproved": DATED, "requestedDate": BEFORE}),
        json!({"markedAsApproved": null, "requestedDate": null}),
    ] {
        let films = films(&over);
        let (ombi, http, _kept) = scripted(vec![(500, LOCKED), (200, films.as_str())]);
        assert_eq!(
            refusal(ombi.ask(Some(MEMBER), &film()).await),
            locked(),
            "{over}"
        );
        assert_eq!(http.requests().len(), 2, "{over}");
    }
    let old = saved_series(&json!({"requestedDate": BEFORE}));
    let (ombi, http, _kept) = scripted(vec![
        (500, LOCKED),
        (200, old.as_str()),
        (500, LOCKED),
        (500, LOCKED),
    ]);
    assert_eq!(
        refusal(ombi.ask(Some(MEMBER), &series(&[])).await),
        locked()
    );
    assert_eq!(refusal(ombi.ask(Some(MEMBER), &film()).await), locked());
    assert_eq!(http.requests().len(), 4);
}

#[tokio::test]
async fn an_ask_left_unanswered_is_not_sent_again() {
    let http = Fake::in_turn(vec![Answer::Late]);
    let kept = kept();
    let ombi = ombi_in(&http, &kept);
    assert!(matches!(
        ombi.ask(Some(MEMBER), &film()).await,
        Err(Failure::Unavailable { .. })
    ));
    assert_eq!(http.requests().len(), 1);
}

#[tokio::test]
async fn an_ask_carrying_no_member_finds_the_request_of_the_adapters_own_account() {
    let own = films(&json!({"requestedUser": {"id": "own", "userType": 1, "userName": ACTING_AS}}));
    let (ombi, _http, _kept) = scripted(vec![
        (500, LOCKED),
        (200, own.as_str()),
        (200, "[]"),
        (200, TOOK),
    ]);
    assert_eq!(ombi.ask(None, &film()).await.ok(), Some(came(12, false)));
}

#[tokio::test]
async fn a_film_already_asked_for_and_never_sent_is_sent_in_the_name_it_was_made_in() {
    for (member, user, answered) in [
        (Some(MEMBER), MEMBER, Some(came(12, false))),
        (Some(MEMBER), OTHER, Some(came(12, false))),
        (None, OTHER, None),
    ] {
        let films = films(&json!({"requestedDate": BEFORE, "requestedUser": {"id": user}}));
        let (ombi, http, _kept) = scripted(vec![
            (200, FILM_ALREADY),
            (200, films.as_str()),
            (200, "[]"),
            (200, TOOK),
        ]);
        let came = ombi.ask(member, &film()).await;
        assert_eq!(came.as_ref().ok(), answered.as_ref(), "{member:?} {user}");
        if answered.is_none() {
            assert_eq!(refusal(came), "\"A Film\" has already been requested");
        }
        assert_eq!(paths(&http), [FILMS, FILMS, RETRIES, APPROVE]);
    }
}

#[tokio::test]
async fn a_film_already_asked_for_is_left_where_it_was_sent_waits_or_ended() {
    for over in [
        json!({"markedAsApproved": DATED}),
        json!({"approved": false}),
        json!({"denied": true}),
        json!({"available": true}),
    ] {
        let films = films(&over);
        let (ombi, http, _kept) = scripted(vec![(200, FILM_ALREADY), (200, films.as_str())]);
        assert_eq!(
            refusal(ombi.ask(Some(MEMBER), &film()).await),
            "\"A Film\" has already been requested",
            "{over}"
        );
        assert_eq!(paths(&http), [FILMS, FILMS], "{over}");
    }
}

#[tokio::test]
async fn a_film_the_curator_refuses_is_refused_in_its_words() {
    let films = films(&json!({}));
    let refused = r#"{"result":false,"message":"No root folder","errorMessage":"No root folder"}"#;
    let (ombi, _http, _kept) = scripted(vec![
        (500, LOCKED),
        (200, films.as_str()),
        (200, "[]"),
        (200, refused),
        (200, "[]"),
    ]);
    assert_eq!(
        refusal(ombi.ask(Some(MEMBER), &film()).await),
        "No root folder; No root folder"
    );
}

#[tokio::test]
async fn seasons_saved_and_never_sent_are_sent_and_not_kept() {
    let children = saved_series(&json!({}));
    let (ombi, http, _kept) = scripted(vec![
        (500, LOCKED),
        (200, children.as_str()),
        (200, "[]"),
        (200, TOOK),
    ]);
    assert_eq!(
        ombi.ask(Some(MEMBER), &series(&[])).await.ok(),
        Some(came(21 + TELEVISION, false))
    );
    assert_eq!(paths(&http), [ASK_SERIES, SERIES, RETRIES, SEND_SERIES]);
    assert!(ombi.unsent_seasons().await.is_empty());
}

#[tokio::test]
async fn seasons_ombi_failed_to_send_for_no_reason_given_are_its_queues_where_it_holds_them() {
    let (children, held, film) = (saved_series(&json!({})), queue(21, 0), queue(21, 1));
    let (ombi, http, _kept) = scripted(vec![
        (200, WORDLESS),
        (200, children.as_str()),
        (200, film.as_str()),
        (200, WORDLESS),
        (200, held.as_str()),
    ]);
    assert_eq!(
        ombi.ask(Some(MEMBER), &series(&[])).await.ok(),
        Some(came(21 + TELEVISION, false))
    );
    assert_eq!(
        paths(&http),
        [ASK_SERIES, SERIES, RETRIES, SEND_SERIES, RETRIES]
    );
    assert!(ombi.unsent_seasons().await.is_empty());
}

/// An Ombi that saved [`MEMBER`]'s season 1, failed to send it twice, and then answers
/// `after` in turn.
async fn stuck(after: Vec<(u16, &str)>) -> (Ombi, Arc<Fake>, Scratch) {
    let children = saved_series(&json!({}));
    let mut replies = vec![
        (500, LOCKED),
        (200, children.as_str()),
        (200, "[]"),
        (500, LOCKED),
        (200, "[]"),
    ];
    replies.extend(after);
    let (ombi, http, kept) = scripted(replies);
    assert_eq!(
        refusal(ombi.ask(Some(MEMBER), &series(&[])).await),
        locked()
    );
    assert_eq!(ombi.unsent_seasons().await, [21]);
    (ombi, http, kept)
}

#[tokio::test]
async fn seasons_that_could_not_be_sent_stand_as_askable_and_the_next_ask_sends_them() {
    let children = saved_series(&json!({"requestedDate": BEFORE}));
    let (ombi, http, _kept) = stuck(vec![
        (200, KNOWN),
        (200, children.as_str()),
        (200, KNOWN),
        (200, SERIES_ALREADY),
        (200, children.as_str()),
        (200, "[]"),
        (200, TOOK),
        (200, KNOWN),
    ])
    .await;
    let detail = ombi.detail(Kind::Tv, "1399", "NL").await.ok().flatten();
    assert!(
        detail.is_some_and(|detail| detail.status == MediaStatus::Unknown
            && detail
                .seasons
                .iter()
                .all(|season| season.status == MediaStatus::Unknown))
    );
    assert_eq!(
        ombi.ask(Some(MEMBER), &series(&[1])).await.ok(),
        Some(came(21 + TELEVISION, false))
    );
    assert!(ombi.unsent_seasons().await.is_empty());
    let detail = ombi.detail(Kind::Tv, "1399", "NL").await.ok().flatten();
    assert!(
        detail.is_some_and(|detail| detail.status == MediaStatus::Processing
            && detail.seasons.first().map(|season| season.status) == Some(MediaStatus::Processing))
    );
    assert_eq!(http.requests().len(), 13);
}

#[tokio::test]
async fn seasons_never_sent_are_sent_beside_others_of_the_series_newly_asked_for() {
    let children = saved_series(&json!({}));
    let (ombi, http, _kept) = stuck(vec![
        (200, r#"{"result":true,"requestId":22}"#),
        (200, children.as_str()),
        (200, "[]"),
        (200, TOOK),
        (200, r#"[{"childRequests":[{"id":22,"approved":true}]}]"#),
    ])
    .await;
    assert_eq!(
        ombi.ask(Some(MEMBER), &series(&[])).await.ok(),
        Some(came(22 + TELEVISION, false))
    );
    assert!(paths(&http).contains(&SEND_SERIES.to_owned()));
    assert!(ombi.unsent_seasons().await.is_empty());
}

#[tokio::test]
async fn an_ask_for_other_seasons_leaves_the_seasons_never_sent_kept() {
    let children = saved_series(&json!({}));
    let (ombi, http, _kept) = stuck(vec![
        (200, KNOWN),
        (200, SERIES_ALREADY),
        (200, children.as_str()),
    ])
    .await;
    assert_eq!(
        refusal(ombi.ask(Some(MEMBER), &series(&[2])).await),
        "We already have episodes requested from series A Series"
    );
    assert_eq!(ombi.unsent_seasons().await, [21]);
    assert_eq!(http.requests().len(), 8);
}

#[tokio::test]
async fn a_series_already_asked_for_is_left_where_none_of_it_is_kept_as_unsent() {
    let (ombi, http, _kept) = scripted(vec![(200, SERIES_ALREADY)]);
    assert_eq!(
        refusal(ombi.ask(Some(MEMBER), &series(&[])).await),
        "We already have episodes requested from series A Series"
    );
    assert_eq!(http.requests().len(), 1);
}

#[tokio::test]
async fn seasons_whose_sending_runs_on_unanswered_are_not_sent_again() {
    let children = saved_series(&json!({}));
    let http = Fake::in_turn(vec![
        Answer::reply(500, LOCKED),
        Answer::reply(200, children),
        Answer::reply(200, "[]"),
        Answer::Late,
    ]);
    let kept = kept();
    let ombi = ombi_in(&http, &kept);
    assert!(matches!(
        ombi.ask(Some(MEMBER), &series(&[])).await,
        Err(Failure::Unavailable { .. })
    ));
    assert!(ombi.unsent_seasons().await.is_empty());
}

#[tokio::test]
async fn seasons_are_sent_where_they_cannot_be_kept() {
    let children = saved_series(&json!({}));
    let (ombi, http, kept) = scripted(vec![
        (500, LOCKED),
        (200, children.as_str()),
        (200, "[]"),
        (200, TOOK),
    ]);
    assert!(std::fs::create_dir(kept.path().join(UNSENT)).is_ok());
    assert!(ombi.ask(Some(MEMBER), &series(&[])).await.is_ok());
    assert_eq!(http.requests().len(), 4);
}

#[tokio::test]
async fn a_film_never_sent_stands_as_askable() {
    let found = |over: &Value| {
        with(
            json!({"id": 603, "approved": true, "requested": true, "available": false,
                   "requestId": 12}),
            over,
        )
        .to_string()
    };
    let (unsent, sent) = (
        saved_film(&json!({})).to_string(),
        saved_film(&json!({"markedAsApproved": DATED})).to_string(),
    );
    for (over, request, status) in [
        (
            json!({}),
            Some((200, unsent.as_str())),
            MediaStatus::Unknown,
        ),
        (
            json!({}),
            Some((200, sent.as_str())),
            MediaStatus::Processing,
        ),
        (json!({}), Some((500, LOCKED)), MediaStatus::Processing),
        (json!({"requestId": 0}), None, MediaStatus::Processing),
        (json!({"available": true}), None, MediaStatus::Available),
        (json!({"approved": false}), None, MediaStatus::Pending),
    ] {
        let found = found(&over);
        let mut replies = vec![(200, found.as_str())];
        replies.extend(request);
        let asked = replies.len();
        let (ombi, http, _kept) = scripted(replies);
        let detail = ombi.detail(Kind::Movies, "603", "NL").await.ok().flatten();
        assert_eq!(detail.map(|detail| detail.status), Some(status), "{over}");
        assert_eq!(http.requests().len(), asked, "{over}");
    }
}

#[test]
fn what_ombi_answers_an_ask_with_is_told_apart() {
    for (status, body, unfiled) in [
        (500, LOCKED, Unfiled::Unclear),
        (204, "", Unfiled::Unclear),
        (200, TOOK, Unfiled::Unclear),
        (200, WORDLESS, Unfiled::Unclear),
        (200, FILM_ALREADY, Unfiled::Already),
        (200, SERIES_ALREADY, Unfiled::Already),
        (
            200,
            r#"{"result":false,"errorMessage":"You have exceeded your Movie request quota!","errorCode":"MovieRequestQuotaExceeded"}"#,
            Unfiled::Refused,
        ),
        (401, "", Unfiled::Refused),
    ] {
        let response = Response {
            status,
            headers: Vec::new(),
            body: body.to_owned(),
        };
        assert_eq!(read(&response), unfiled, "{status} {body}");
    }
}
