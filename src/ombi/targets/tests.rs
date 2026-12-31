use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{
    Endpoint, Failure, FulfilmentTarget, QualityProfile, RegisteredTarget, Requests, TargetFiling,
};
use serde_json::{json, Value};

use super::super::testing::{body, paths, scripted};
use super::{capitalised, number};

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

fn at(host: &str, port: u16) -> Endpoint {
    Endpoint {
        host: host.to_owned(),
        port,
        base: String::new(),
    }
}

fn sonarr() -> String {
    json!({"enabled": true, "ip": "sonarr", "port": 8989, "subDir": null, "apiKey": "sonarr-key",
           "qualityProfile": "4", "rootPath": "2", "languageProfile": 1})
    .to_string()
}

fn radarr(enabled: bool) -> String {
    json!({
        "radarr": {"enabled": enabled, "ip": "radarr", "port": 7878, "subDir": "", "apiKey": "radarr-key",
                   "defaultQualityProfile": "6", "defaultRootPath": "/data/movies", "minimumAvailability": "announced"},
        "radarr4K": {"enabled": true, "ip": "radarr-4k", "port": 7878},
    })
    .to_string()
}

fn held(kind: Kind) -> RegisteredTarget {
    match kind {
        Kind::Tv => RegisteredTarget {
            id: "sonarr".to_owned(),
            at: at("sonarr", 8989),
            key: "sonarr-key".to_owned(),
            kind,
        },
        Kind::Movies => RegisteredTarget {
            id: "radarr".to_owned(),
            at: at("radarr", 7878),
            key: "radarr-key".to_owned(),
            kind,
        },
    }
}

fn target(kind: Kind, folder: &str) -> FulfilmentTarget {
    FulfilmentTarget {
        name: "named".to_owned(),
        at: at("curator", 8989),
        moved_from: None,
        key: "minted-key".to_owned(),
        kind,
        profile: QualityProfile {
            id: 4,
            name: "HD-1080p".to_owned(),
        },
        folder: folder.to_owned(),
    }
}

const NONE_HELD: &str = r#"{"enabled":false,"ip":null}"#;

const ROOTS: &str = r#"[{"id":1,"path":"/data/anime"},{"id":2,"path":"/data/tv"}]"#;

#[tokio::test]
async fn the_one_curator_of_each_kind_is_listed_where_it_is_switched_on() {
    let films = radarr(true);
    let series = sonarr();
    let (ombi, http, _kept) = scripted(vec![
        (200, films.as_str()),
        (200, series.as_str()),
        (200, radarr(false).as_str()),
        (200, NONE_HELD),
    ]);
    assert_eq!(
        Requests::fulfilment_targets(&ombi).await.ok(),
        Some(vec![held(Kind::Movies), held(Kind::Tv)])
    );
    assert_eq!(
        Requests::fulfilment_targets(&ombi).await.ok(),
        Some(Vec::new())
    );
    assert_eq!(
        paths(&http).get(..2),
        Some(
            [
                "/api/v1/Settings/radarr".to_owned(),
                "/api/v1/Settings/sonarr".to_owned()
            ]
            .as_slice()
        )
    );
}

#[tokio::test]
async fn a_series_curator_is_made_the_one_ombi_holds_its_folder_filed_by_sonarrs_id() {
    let (ombi, http, _kept) = scripted(vec![
        (200, r#"{"enabled":false,"languageProfile":1}"#),
        (200, ROOTS),
        (200, "true"),
    ]);
    assert!(
        Requests::add_fulfilment_target(&ombi, &target(Kind::Tv, "/data/tv"))
            .await
            .is_ok()
    );
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Settings/sonarr",
            "/api/v1/Sonarr/RootFolders",
            "/api/v1/Settings/sonarr"
        ]
    );
    assert_eq!(
        body(&http, 2),
        json!({"enabled": true, "languageProfile": 1, "ip": "curator", "port": 8989, "subDir": "",
               "apiKey": "minted-key", "ssl": false, "seasonFolders": true,
               "qualityProfile": "4", "rootPath": "2"})
    );
    assert_eq!(body(&http, 1).get("apiKey"), Some(&json!("minted-key")));
}

#[tokio::test]
async fn a_film_curator_is_made_the_one_ombi_holds_and_its_slot_for_the_higher_quality_left() {
    let (ombi, http, _kept) = scripted(vec![
        (
            200,
            r#"{"radarr":{"enabled":false},"radarr4K":{"enabled":true,"ip":"radarr-4k"}}"#,
        ),
        (200, "true"),
        (
            200,
            r#"{"radarr":{"enabled":false,"minimumAvailability":"inCinemas"},"radarr4K":null}"#,
        ),
        (200, "true"),
    ]);
    assert!(
        Requests::add_fulfilment_target(&ombi, &target(Kind::Movies, "/data/movies"))
            .await
            .is_ok()
    );
    assert_eq!(
        body(&http, 1),
        json!({
            "radarr": {"enabled": true, "ip": "curator", "port": 8989, "subDir": "", "apiKey": "minted-key",
                       "ssl": false, "minimumAvailability": "released",
                       "defaultQualityProfile": "4", "defaultRootPath": "/data/movies"},
            "radarr4K": {"enabled": true, "ip": "radarr-4k"},
        })
    );
    assert!(
        Requests::add_fulfilment_target(&ombi, &target(Kind::Movies, "/data/movies"))
            .await
            .is_ok()
    );
    assert_eq!(
        body(&http, 3)
            .get("radarr")
            .and_then(|one| one.get("minimumAvailability")),
        Some(&json!("inCinemas"))
    );
}

#[tokio::test]
async fn a_second_curator_of_a_kind_an_unknown_folder_or_an_address_ombi_cannot_be_told_is_refused()
{
    let series = sonarr();
    let (ombi, http, _kept) = scripted(vec![
        (200, series.as_str()),
        (200, NONE_HELD),
        (200, ROOTS),
        (200, "[]"),
        (200, r#"{"radarr":null}"#),
    ]);
    assert_eq!(
        refusal(Requests::add_fulfilment_target(&ombi, &target(Kind::Tv, "/data/tv")).await),
        "Ombi hands series to one sonarr alone, and holds one already"
    );
    assert_eq!(
        refusal(Requests::add_fulfilment_target(&ombi, &target(Kind::Tv, "/data/elsewhere")).await),
        "the Sonarr Ombi hands series to holds no root folder \"/data/elsewhere\""
    );
    assert_eq!(
        refusal(Requests::add_fulfilment_target(&ombi, &target(Kind::Tv, "/data/tv")).await),
        "the curators Ombi hands requests to are not in the shape expected"
    );
    assert_eq!(
        refusal(
            Requests::add_fulfilment_target(&ombi, &target(Kind::Movies, "/data/movies")).await
        ),
        "the curators Ombi hands requests to are not in the shape expected"
    );
    let films = radarr(true);
    let (holding_films, _, _films_kept) = scripted(vec![(200, films.as_str())]);
    assert_eq!(
        refusal(
            Requests::add_fulfilment_target(&holding_films, &target(Kind::Movies, "/data/movies"))
                .await
        ),
        "Ombi hands films to one radarr alone, and holds one already"
    );
    let mut nowhere = target(Kind::Tv, "/data/tv");
    nowhere.at.host = "not a host".to_owned();
    assert!(
        refusal(Requests::add_fulfilment_target(&ombi, &nowhere).await)
            .starts_with("that is not an address")
    );
    assert_eq!(http.requests().len(), 5);
}

#[tokio::test]
async fn a_held_curator_is_moved_and_refiled_in_place() {
    let series = sonarr();
    let films = radarr(true);
    let (ombi, http, _kept) = scripted(vec![
        (200, series.as_str()),
        (200, "true"),
        (200, films.as_str()),
        (200, "true"),
        (200, series.as_str()),
        (200, ROOTS),
        (200, "true"),
    ]);
    assert!(Requests::move_fulfilment_target(
        &ombi,
        &held(Kind::Tv),
        &at("sonarr-new", 8990),
        "new-key"
    )
    .await
    .is_ok());
    let moved = body(&http, 1);
    assert_eq!(
        [
            moved.get("ip"),
            moved.get("port"),
            moved.get("apiKey"),
            moved.get("rootPath")
        ],
        [
            Some(&json!("sonarr-new")),
            Some(&json!(8990)),
            Some(&json!("new-key")),
            Some(&json!("2"))
        ]
    );
    let filing = TargetFiling {
        profile: QualityProfile {
            id: 9,
            name: "Any".to_owned(),
        },
        folder: "/data/films".to_owned(),
    };
    assert!(
        Requests::refile_fulfilment_target(&ombi, &held(Kind::Movies), &filing)
            .await
            .is_ok()
    );
    let refiled = body(&http, 3).get("radarr").cloned().unwrap_or(Value::Null);
    assert_eq!(
        [
            refiled.get("defaultQualityProfile"),
            refiled.get("defaultRootPath")
        ],
        [Some(&json!("9")), Some(&json!("/data/films"))]
    );
    let anime = TargetFiling {
        profile: QualityProfile {
            id: 5,
            name: "Anime".to_owned(),
        },
        folder: "/data/anime".to_owned(),
    };
    assert!(
        Requests::refile_fulfilment_target(&ombi, &held(Kind::Tv), &anime)
            .await
            .is_ok()
    );
    assert_eq!(body(&http, 6).get("rootPath"), Some(&json!("1")));
}

#[tokio::test]
async fn a_curator_ombi_no_longer_holds_is_not_moved() {
    let series = sonarr();
    let (ombi, http, _kept) = scripted(vec![(200, NONE_HELD), (200, series.as_str())]);
    assert_eq!(
        refusal(
            Requests::move_fulfilment_target(&ombi, &held(Kind::Tv), &at("sonarr", 8989), "key")
                .await
        ),
        "Ombi no longer holds the sonarr it listed"
    );
    let mut renamed = held(Kind::Tv);
    renamed.id = "radarr".to_owned();
    assert_eq!(
        refusal(
            Requests::move_fulfilment_target(&ombi, &renamed, &at("sonarr", 8989), "key").await
        ),
        "Ombi no longer holds the radarr it listed"
    );
    assert!(refusal(
        Requests::move_fulfilment_target(&ombi, &held(Kind::Tv), &at("", 8989), "key").await
    )
    .starts_with("that is not an address"));
    assert_eq!(http.requests().len(), 2);
    let (unshaped, _, _unshaped_kept) = scripted(vec![(200, r#"{"radarr":null}"#)]);
    assert_eq!(
        refusal(
            Requests::move_fulfilment_target(
                &unshaped,
                &held(Kind::Movies),
                &at("radarr", 7878),
                "key"
            )
            .await
        ),
        "the curators Ombi hands requests to are not in the shape expected"
    );
}

#[tokio::test]
async fn a_held_curators_filing_is_named_as_the_curator_names_it() {
    let series = sonarr();
    let films = radarr(true);
    let (ombi, _http, _kept) = scripted(vec![
        (200, series.as_str()),
        (200, ROOTS),
        (200, r#"[{"id":4,"name":"HD-1080p"}]"#),
        (200, films.as_str()),
        (200, r#"[{"id":5,"name":"Other"}]"#),
    ]);
    assert_eq!(
        Requests::fulfilment_target_filing(&ombi, &held(Kind::Tv))
            .await
            .ok(),
        Some(TargetFiling {
            profile: QualityProfile {
                id: 4,
                name: "HD-1080p".to_owned()
            },
            folder: "/data/tv".to_owned(),
        })
    );
    assert_eq!(
        Requests::fulfilment_target_filing(&ombi, &held(Kind::Movies))
            .await
            .ok(),
        Some(TargetFiling {
            profile: QualityProfile {
                id: 6,
                name: String::new()
            },
            folder: "/data/movies".to_owned(),
        })
    );
}

#[tokio::test]
async fn a_filing_ombi_does_not_name_is_refused() {
    let unprofiled =
        json!({"enabled": true, "ip": "sonarr", "port": 8989, "rootPath": "2"}).to_string();
    let unrooted =
        json!({"enabled": true, "ip": "sonarr", "port": 8989, "qualityProfile": "4"}).to_string();
    let lost = json!({"enabled": true, "ip": "sonarr", "port": 8989, "qualityProfile": "4", "rootPath": "7"}).to_string();
    let pathless = json!({"radarr": {"enabled": true, "ip": "radarr", "port": 7878, "defaultQualityProfile": "6", "defaultRootPath": ""}}).to_string();
    let (ombi, _http, _kept) = scripted(vec![
        (200, unprofiled.as_str()),
        (200, unrooted.as_str()),
        (200, lost.as_str()),
        (200, ROOTS),
        (200, pathless.as_str()),
    ]);
    let unnamed = "Ombi names no quality profile or root folder for its sonarr";
    for _ in 0..3 {
        assert_eq!(
            refusal(Requests::fulfilment_target_filing(&ombi, &held(Kind::Tv)).await),
            unnamed
        );
    }
    assert_eq!(
        refusal(Requests::fulfilment_target_filing(&ombi, &held(Kind::Movies)).await),
        "Ombi names no quality profile or root folder for its radarr"
    );
}

/// Said of a Radarr Ombi could not reach, whatever Ombi says of it.
const NOT_REACHED: &str = "Ombi could not reach the radarr it was given: see whether it runs, and \
     whether its address and its key are right";

#[tokio::test]
async fn a_curator_is_tested_by_ombis_own_test() {
    let (ombi, http, _kept) = scripted(vec![
        (200, r#"{"isValid":true,"version":"4.0.0"}"#),
        (
            200,
            r#"{"isValid":false,"additionalInformation":"Unauthorized"}"#,
        ),
        (200, r#"{"isValid":false,"additionalInformation":""}"#),
    ]);
    assert!(
        Requests::test_fulfilment_target(&ombi, Kind::Tv, &at("sonarr", 8989), "key")
            .await
            .is_ok()
    );
    assert_eq!(
        body(&http, 0),
        json!({"ip": "sonarr", "port": 8989, "subDir": "", "apiKey": "key", "ssl": false, "enabled": true})
    );
    assert_eq!(
        refusal(
            Requests::test_fulfilment_target(&ombi, Kind::Movies, &at("radarr", 7878), "key").await
        ),
        NOT_REACHED
    );
    assert_eq!(
        refusal(
            Requests::test_fulfilment_target(&ombi, Kind::Movies, &at("radarr", 7878), "key").await
        ),
        NOT_REACHED
    );
    assert!(refusal(
        Requests::test_fulfilment_target(&ombi, Kind::Tv, &at("sonarr", 0), "key").await
    )
    .starts_with("that is not an address"));
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Tester/sonarr",
            "/api/v1/Tester/radarr",
            "/api/v1/Tester/radarr"
        ]
    );
}

#[test]
fn a_number_ombi_writes_as_text_or_as_a_number_is_read() {
    assert_eq!(number(Some(&json!("4"))), Some(4));
    assert_eq!(number(Some(&json!(4))), Some(4));
    assert_eq!(number(Some(&json!("four"))), None);
    assert_eq!(number(None), None);
    assert_eq!(capitalised("sonarr"), "Sonarr");
    assert_eq!(capitalised(""), "");
}
