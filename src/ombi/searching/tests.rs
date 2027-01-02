use lemonfiber_ports::http::Method;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{Asked, Failure, MediaStatus, Searching, Season, Wish};
use serde_json::json;

use super::super::testing::{body, paths, scripted, sent, MEMBER};
use super::super::TELEVISION;
use super::{encoded, released, season_status, year_of, EpisodeHeld};

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

fn wish(kind: Kind, id: &str, seasons: &[u32]) -> Wish {
    Wish {
        id: id.to_owned(),
        kind,
        seasons: seasons.to_vec(),
    }
}

const SERIES: &str = r#"{
    "id": 1399, "title": "A Series", "firstAired": "2011-04-17", "overview": "Houses at war.",
    "images": {"original": "", "medium": "https://img/medium.jpg"},
    "fullyAvailable": false, "partlyAvailable": false, "approved": false, "requested": true,
    "seasonRequests": [
        {"seasonNumber": 1, "episodes": [{"episodeNumber": 1, "available": true}, {"episodeNumber": 2, "available": true}]},
        {"seasonNumber": 2, "episodes": [{"episodeNumber": 1, "available": true}, {"episodeNumber": 2}]},
        {"seasonNumber": 3, "episodes": [{"episodeNumber": 1, "approved": true}]},
        {"seasonNumber": 4, "episodes": [{"episodeNumber": 1, "requested": true}]},
        {"seasonNumber": 5, "episodes": []}
    ]
}"#;

#[tokio::test]
async fn a_search_answers_every_title_ombi_finds_on_one_page() {
    let found = json!([
        {"id": "603", "mediaType": "movie", "title": "A Film", "poster": "/poster.jpg"},
        {"id": "1399", "mediaType": "tv", "title": "A Series", "poster": ""},
        {"id": "17", "mediaType": "person", "title": "Somebody"},
        {"id": "", "mediaType": "movie", "title": "Nameless"},
    ])
    .to_string();
    let (ombi, http, _kept) = scripted(vec![(200, found.as_str()), (200, found.as_str())]);
    let page = ombi.search("the thing & more", &[], 1).await;
    let titles: Vec<(String, Kind, Option<String>)> = page
        .as_ref()
        .map(|page| {
            page.titles
                .iter()
                .map(|one| (one.id.clone(), one.kind, one.poster.clone()))
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        titles,
        [
            (
                "603".to_owned(),
                Kind::Movies,
                Some("/poster.jpg".to_owned())
            ),
            ("1399".to_owned(), Kind::Tv, None),
        ]
    );
    assert!(page.is_ok_and(|page| page.next.is_none()
        && page
            .titles
            .iter()
            .all(|one| one.status == MediaStatus::Unknown && one.year.is_none())));
    assert_eq!(
        sent(&http).first(),
        Some(&(
            Method::Post,
            "/api/v2/Search/multi/the%20thing%20%26%20more".to_owned(),
            Some(
                json!({"movies": true, "tvShows": true, "music": false, "people": false})
                    .to_string()
            ),
        ))
    );
    let films = ombi.search("thing", &[Kind::Movies], 1).await;
    assert!(films.is_ok_and(|page| page.titles.iter().all(|one| one.kind == Kind::Movies)));
    assert_eq!(
        body(&http, 1),
        json!({"movies": true, "tvShows": false, "music": false, "people": false})
    );
    assert!(ombi
        .search("thing", &[], 2)
        .await
        .is_ok_and(|page| page.titles.is_empty()));
    assert!(ombi
        .search("  ", &[], 1)
        .await
        .is_ok_and(|page| page.titles.is_empty()));
    assert_eq!(http.requests().len(), 2);
}

#[tokio::test]
async fn a_films_detail_is_what_ombi_holds_of_it() {
    let film = json!({"id": 603, "title": "A Film", "releaseDate": "1999-03-30T00:00:00", "overview": "Woken.",
                      "posterPath": "/poster.jpg", "available": false, "approved": true, "requested": true});
    let coming =
        json!({"id": 9, "title": "", "releaseDate": "2999-01-01T00:00:00", "available": true});
    let (ombi, http, _kept) = scripted(vec![
        (200, film.to_string().as_str()),
        (200, coming.to_string().as_str()),
        (404, ""),
        (200, "null"),
        (200, r#"{"id":0}"#),
    ]);
    let detail = ombi.detail(Kind::Movies, "603", "NL").await.ok().flatten();
    assert!(detail
        .as_ref()
        .is_some_and(|detail| detail.title.as_deref() == Some("A Film")
            && detail.year == Some(1999)
            && detail.status == MediaStatus::Processing
            && detail.overview.as_deref() == Some("Woken.")
            && detail.certification.is_none()
            && detail.released
            && detail.seasons.is_empty()
            && detail.poster.as_deref() == Some("/poster.jpg")));
    let coming = ombi.detail(Kind::Movies, "9", "NL").await.ok().flatten();
    assert!(coming.is_some_and(|detail| detail.title.is_none()
        && !detail.released
        && detail.status == MediaStatus::Available));
    for _ in 0..3 {
        assert_eq!(ombi.detail(Kind::Movies, "5", "NL").await.ok(), Some(None));
    }
    assert_eq!(
        ombi.detail(Kind::Movies, "not-a-number", "NL").await.ok(),
        Some(None)
    );
    assert_eq!(
        paths(&http).first().map(String::as_str),
        Some("/api/v2/Search/movie/603")
    );
    assert_eq!(http.requests().len(), 5);
}

#[tokio::test]
async fn a_series_detail_holds_each_season_and_where_it_stands() {
    let (ombi, http, _kept) = scripted(vec![
        (200, SERIES),
        (200, r#"{"id":5,"fullyAvailable":true,"images":null}"#),
        (200, r#"{"id":6,"partlyAvailable":true}"#),
        (200, r#"{"id":7}"#),
    ]);
    let detail = ombi.detail(Kind::Tv, "1399", "NL").await.ok().flatten();
    assert!(detail
        .as_ref()
        .is_some_and(|detail| detail.year == Some(2011)
            && detail.released
            && detail.status == MediaStatus::Pending
            && detail.poster.as_deref() == Some("https://img/medium.jpg")));
    assert_eq!(
        detail.map(|detail| detail.seasons),
        Some(vec![
            Season {
                number: 1,
                status: MediaStatus::Available
            },
            Season {
                number: 2,
                status: MediaStatus::PartlyAvailable
            },
            Season {
                number: 3,
                status: MediaStatus::Processing
            },
            Season {
                number: 4,
                status: MediaStatus::Pending
            },
            Season {
                number: 5,
                status: MediaStatus::Unknown
            },
        ])
    );
    let statuses: Vec<Option<MediaStatus>> = [
        ombi.detail(Kind::Tv, "5", "NL").await,
        ombi.detail(Kind::Tv, "6", "NL").await,
        ombi.detail(Kind::Tv, "7", "NL").await,
    ]
    .into_iter()
    .map(|detail| detail.ok().flatten().map(|detail| detail.status))
    .collect();
    assert_eq!(
        statuses,
        [
            Some(MediaStatus::Available),
            Some(MediaStatus::PartlyAvailable),
            Some(MediaStatus::Unknown)
        ]
    );
    assert_eq!(
        paths(&http).first().map(String::as_str),
        Some("/api/v2/Search/tv/moviedb/1399")
    );
}

#[tokio::test]
async fn a_film_is_asked_for_on_a_members_behalf_and_read_back() {
    let (ombi, http, _kept) = scripted(vec![
        (200, r#"{"result":true,"requestId":12}"#),
        (200, r#"[{"id":12,"approved":false}]"#),
        (200, r#"{"result":true,"requestId":13}"#),
        (200, r#"[{"id":13,"approved":true}]"#),
    ]);
    assert_eq!(
        ombi.ask(Some(MEMBER), &wish(Kind::Movies, "603", &[]))
            .await
            .ok(),
        Some(Asked {
            request: 12,
            waiting: true
        })
    );
    assert_eq!(
        body(&http, 0),
        json!({"theMovieDbId": 603, "requestOnBehalf": MEMBER, "is4kRequest": false})
    );
    assert_eq!(
        ombi.ask(None, &wish(Kind::Movies, "604", &[])).await.ok(),
        Some(Asked {
            request: 13,
            waiting: false
        })
    );
    assert_eq!(
        body(&http, 2),
        json!({"theMovieDbId": 604, "is4kRequest": false})
    );
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Request/movie",
            "/api/v1/Request/movie",
            "/api/v1/Request/movie",
            "/api/v1/Request/movie"
        ]
    );
}

#[tokio::test]
async fn a_series_is_asked_for_whole_or_by_the_episodes_of_the_seasons_named() {
    let (ombi, http, _kept) = scripted(vec![
        (200, r#"{"result":true,"requestId":21}"#),
        (200, r#"[{"childRequests":[{"id":21,"approved":true}]}]"#),
        (200, SERIES),
        (200, r#"{"result":true,"requestId":22}"#),
        (200, "[]"),
    ]);
    assert_eq!(
        ombi.ask(Some(MEMBER), &wish(Kind::Tv, "1399", &[]))
            .await
            .ok(),
        Some(Asked {
            request: 21 + TELEVISION,
            waiting: false
        })
    );
    assert_eq!(
        body(&http, 0),
        json!({"theMovieDbId": 1399, "requestOnBehalf": MEMBER, "requestAll": true,
               "latestSeason": false, "firstSeason": false, "seasons": []})
    );
    assert_eq!(
        ombi.ask(None, &wish(Kind::Tv, "1399", &[2])).await.ok(),
        Some(Asked {
            request: 22 + TELEVISION,
            waiting: true
        })
    );
    assert_eq!(
        body(&http, 3),
        json!({"theMovieDbId": 1399, "requestAll": false, "latestSeason": false, "firstSeason": false,
               "seasons": [{"seasonNumber": 2, "episodes": [{"episodeNumber": 1}, {"episodeNumber": 2}]}]})
    );
    assert_eq!(
        paths(&http),
        [
            "/api/v2/Requests/tv",
            "/api/v1/Request/tv",
            "/api/v2/Search/tv/moviedb/1399",
            "/api/v2/Requests/tv",
            "/api/v1/Request/tv",
        ]
    );
}

#[tokio::test]
async fn an_ask_ombi_cannot_file_is_refused_in_its_own_words_or_before_it_is_sent() {
    let (ombi, http, _kept) = scripted(vec![
        (
            200,
            r#"{"result":false,"errorMessage":"You have exceeded your Movie request quota!"}"#,
        ),
        (200, r#"{"result":true}"#),
        (200, "[]"),
        (200, SERIES),
        (404, ""),
    ]);
    assert_eq!(
        refusal(ombi.ask(None, &wish(Kind::Movies, "603", &[])).await),
        "You have exceeded your Movie request quota!"
    );
    assert_eq!(
        refusal(ombi.ask(None, &wish(Kind::Movies, "603", &[])).await),
        "Ombi took the request without saying what it filed it under"
    );
    assert_eq!(
        refusal(ombi.ask(None, &wish(Kind::Tv, "1399", &[5])).await),
        "Ombi knows no episode of season 5"
    );
    assert_eq!(
        refusal(ombi.ask(None, &wish(Kind::Tv, "1399", &[1])).await),
        "Ombi knows no series by that id"
    );
    assert_eq!(
        refusal(ombi.ask(None, &wish(Kind::Movies, "the-matrix", &[])).await),
        "Ombi knows no title by that id"
    );
    assert_eq!(
        refusal(
            ombi.ask(Some("../Identity"), &wish(Kind::Movies, "603", &[]))
                .await
        ),
        "that is not an account Ombi holds"
    );
    assert_eq!(http.requests().len(), 5);
}

#[test]
fn dates_years_and_terms_are_read_and_written_as_ombi_does() {
    assert_eq!(year_of(Some("0000-01-01")), None);
    assert_eq!(year_of(Some("20")), None);
    assert_eq!(year_of(None), None);
    assert!(!released(Some("not a date")));
    assert!(!released(None));
    assert_eq!(encoded("Amélie/2"), "Am%C3%A9lie%2F2");
    assert_eq!(season_status(&[]), MediaStatus::Unknown);
    let all_here = [EpisodeHeld {
        episode_number: 1,
        available: true,
        approved: false,
        requested: false,
    }];
    assert_eq!(season_status(&all_here), MediaStatus::Available);
}
