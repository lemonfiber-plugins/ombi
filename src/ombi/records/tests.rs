use lemonfiber_ports::instant::Instant;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{MediaStatus, RequestStatus, Requests};
use serde_json::json;

use super::super::testing::{paths, scripted, JELLYFIN_ID, MEMBER};
use super::super::TELEVISION;
use super::{filed, media_status, request_status};

fn films() -> String {
    json!([
        {"id": 3, "requestedDate": "2026-12-14T09:30:00.1234567", "approved": false, "available": false,
         "denied": null, "theMovieDbId": 603,
         "requestedUser": {"id": MEMBER, "userType": 5, "userName": "member", "alias": "", "apiToken": "never-read"}},
        {"id": 4, "approved": true, "available": true, "theMovieDbId": 0,
         "requestedByAlias": "the hallway tablet"},
    ])
    .to_string()
}

fn series() -> String {
    json!([
        {"externalProviderId": 1399, "childRequests": [
            {"id": 7, "requestedDate": "2026-12-13T08:00:00", "approved": true, "available": false,
             "requestedUser": {"userName": "Someone", "alias": "Sam"},
             "seasonRequests": [{"episodes": [{"available": true}, {"available": false}]}]},
            {"id": 8, "denied": true, "requestedUser": {"id": MEMBER, "userType": 5, "userName": "member"}},
            {"id": 9, "requestedUser": {"id": "local", "userType": 1, "userName": "Member"}},
            {"id": 10, "requestedUser": {"id": "local", "userType": 5, "userName": "member"}},
        ]},
        {"externalProviderId": 0, "childRequests": []},
    ])
    .to_string()
}

fn holding() -> String {
    json!([
        {"id": MEMBER, "userName": "member", "userType": 5},
        {"id": "local", "userName": "Member", "userType": 1},
        {"id": "stranger", "userName": "Nobody", "userType": 5},
    ])
    .to_string()
}

#[tokio::test]
async fn every_film_and_every_season_request_is_one_household_request() {
    let (films, series, held) = (films(), series(), holding());
    let accounts = format!(r#"[{{"id":"{JELLYFIN_ID}","username":"Member"}}]"#);
    let (ombi, http, _kept) = scripted(vec![
        (200, films.as_str()),
        (200, series.as_str()),
        (200, accounts.as_str()),
        (200, held.as_str()),
    ]);
    let requests = Requests::requests(&ombi).await.unwrap_or_default();
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Request/movie",
            "/api/v1/Request/tv",
            "/api/v1/Jellyfin/users",
            "/api/v1/Identity/Users",
        ]
    );
    let read: Vec<_> = requests
        .iter()
        .map(|one| {
            (
                one.id,
                one.member.as_str(),
                one.member_id.as_deref(),
                one.kind,
                one.title_id.as_deref(),
                one.request_status,
                one.media_status,
            )
        })
        .collect();
    assert_eq!(
        read,
        [
            (
                3,
                "member",
                Some(JELLYFIN_ID),
                Some(Kind::Movies),
                Some("603"),
                Some(RequestStatus::Pending),
                Some(MediaStatus::Pending)
            ),
            (
                4,
                "the hallway tablet",
                None,
                Some(Kind::Movies),
                None,
                Some(RequestStatus::Completed),
                Some(MediaStatus::Available)
            ),
            (
                7 + TELEVISION,
                "Sam",
                None,
                Some(Kind::Tv),
                Some("1399"),
                Some(RequestStatus::Approved),
                Some(MediaStatus::PartlyAvailable)
            ),
            (
                8 + TELEVISION,
                "member",
                Some(JELLYFIN_ID),
                Some(Kind::Tv),
                Some("1399"),
                Some(RequestStatus::Declined),
                Some(MediaStatus::Unknown)
            ),
            (
                9 + TELEVISION,
                "Member",
                None,
                Some(Kind::Tv),
                Some("1399"),
                Some(RequestStatus::Pending),
                Some(MediaStatus::Pending)
            ),
            (
                10 + TELEVISION,
                "member",
                None,
                Some(Kind::Tv),
                Some("1399"),
                Some(RequestStatus::Pending),
                Some(MediaStatus::Pending)
            ),
        ]
    );
    assert_eq!(
        requests.first().and_then(|one| one.made),
        Instant::from_service_text("2026-12-14T09:30:00")
    );
    assert!(requests
        .iter()
        .all(|one| one.arrived.is_none() && one.item.is_none()));
}

#[test]
fn a_status_reads_as_ombi_holds_it() {
    assert_eq!(
        request_status(true, false, Some(false)),
        RequestStatus::Approved
    );
    assert_eq!(
        media_status(true, false, false, None),
        MediaStatus::Processing
    );
}

#[test]
fn a_number_names_a_film_below_the_offset_and_a_season_request_above_it() {
    assert_eq!(filed(5), Some((Kind::Movies, 5)));
    assert_eq!(filed(5 + TELEVISION), Some((Kind::Tv, 5)));
    assert_eq!(filed(0), None);
    assert_eq!(filed(-1), None);
    assert_eq!(filed(TELEVISION), None);
    assert_eq!(filed(i64::from(i32::MAX) + 1), None);
    assert_eq!(filed(TELEVISION * 2), None);
}
