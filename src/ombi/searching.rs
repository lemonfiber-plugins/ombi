//! Finding a title through Ombi and asking for it on a member's behalf: one search that
//! answers every title at once, the detail Ombi keeps of one, and a request made for the
//! member Ombi holds.

use std::time::SystemTime;

use async_trait::async_trait;
use lemonfiber_ports::http::{Method, Response};
use lemonfiber_ports::instant::Instant;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{
    Asked, Detail, Failure, Found, MediaStatus, Page, Searching, Season, Wish,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::members::an_identity;
use super::records::{films, seasons, Film};
use super::sending::Ask;
use super::{Ombi, TELEVISION};

const FILM: &str = "movie";

const SERIES: &str = "tv";

const NOT_FOUND: u16 = 404;

/// The bytes a search term keeps as they are in the path it is sent in.
const KEPT: &[u8] = b"-._~";

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hit {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    media_type: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    poster: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FilmDetail {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    release_date: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    poster_path: Option<String>,
    #[serde(default)]
    available: bool,
    #[serde(default)]
    request_id: i64,
    #[serde(flatten)]
    asked: Requested,
}

/// Whether anybody asked for a title, and whether that was approved.
#[derive(Default, Deserialize)]
struct Requested {
    #[serde(default)]
    approved: bool,
    #[serde(default)]
    requested: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeriesDetail {
    #[serde(default)]
    id: i64,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    first_aired: Option<String>,
    #[serde(default)]
    overview: Option<String>,
    #[serde(default)]
    images: Option<Images>,
    #[serde(default)]
    fully_available: bool,
    #[serde(default)]
    partly_available: bool,
    #[serde(flatten)]
    asked: Requested,
    #[serde(default)]
    season_requests: Vec<SeasonHeld>,
}

#[derive(Default, Deserialize)]
struct Images {
    #[serde(default)]
    original: Option<String>,
    #[serde(default)]
    medium: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SeasonHeld {
    #[serde(default)]
    season_number: u32,
    #[serde(default)]
    episodes: Vec<EpisodeHeld>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct EpisodeHeld {
    #[serde(default)]
    episode_number: u32,
    #[serde(default)]
    available: bool,
    #[serde(default)]
    approved: bool,
    #[serde(default)]
    requested: bool,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Made {
    #[serde(default)]
    request_id: i64,
}

#[async_trait]
impl Searching for Ombi {
    async fn search(&self, term: &str, kinds: &[Kind], page: u32) -> Result<Page, Failure> {
        if page > 1 || term.trim().is_empty() {
            return Ok(Page::default());
        }
        let every = kinds.is_empty();
        let body = json!({
            "movies": every || kinds.contains(&Kind::Movies),
            "tvShows": every || kinds.contains(&Kind::Tv),
            "music": false,
            "people": false,
        });
        let response = self
            .send_v2(
                Method::Post,
                &format!("/Search/multi/{}", encoded(term)),
                Some(body.to_string()),
            )
            .await?;
        let found: Vec<Hit> = self
            .endpoint
            .decode(&response, "what Ombi found could not be read")?;
        let titles = found
            .into_iter()
            .filter_map(|one| {
                let kind = match one.media_type.as_str() {
                    FILM => Kind::Movies,
                    SERIES => Kind::Tv,
                    _ => return None,
                };
                Some(Found {
                    id: one.id.filter(|id| !id.is_empty())?,
                    kind,
                    title: one.title.unwrap_or_default(),
                    year: None,
                    status: MediaStatus::Unknown,
                    poster: one.poster.filter(|poster| !poster.is_empty()),
                })
            })
            .filter(|found| every || kinds.contains(&found.kind))
            .collect();
        Ok(Page { titles, next: None })
    }

    async fn detail(&self, kind: Kind, id: &str, _region: &str) -> Result<Option<Detail>, Failure> {
        let Some(number) = numbered(id) else {
            return Ok(None);
        };
        match kind {
            Kind::Movies => {
                let Some(film) = self
                    .held::<FilmDetail>(&format!("/Search/movie/{number}"))
                    .await?
                else {
                    return Ok(None);
                };
                if film.id <= 0 {
                    return Ok(None);
                }
                let unsent = self.film_unsent(&film).await;
                let mut detail = film_detail(film);
                if unsent {
                    detail.status = MediaStatus::Unknown;
                }
                Ok(Some(detail))
            }
            Kind::Tv => {
                let Some(series) = self
                    .held::<SeriesDetail>(&format!("/Search/tv/moviedb/{number}"))
                    .await?
                else {
                    return Ok(None);
                };
                if series.id <= 0 {
                    return Ok(None);
                }
                let mut detail = series_detail(series);
                let unsent = self.seasons_unsent(number).await;
                askable_again(&mut detail, &unsent);
                Ok(Some(detail))
            }
        }
    }

    async fn ask(&self, member: Option<&str>, wish: &Wish) -> Result<Asked, Failure> {
        let number =
            numbered(&wish.id).ok_or_else(|| self.refused("Ombi knows no title by that id"))?;
        let mut body = Map::new();
        body.insert("theMovieDbId".to_owned(), json!(number));
        if let Some(member) = member {
            if !an_identity(member) {
                return Err(self.refused("that is not an account Ombi holds"));
            }
            body.insert("requestOnBehalf".to_owned(), json!(member));
        }
        let ask = Ask {
            member,
            wish,
            number,
            at: Instant::of(SystemTime::now()),
        };
        match wish.kind {
            Kind::Movies => {
                body.insert("is4kRequest".to_owned(), json!(false));
                let response = self
                    .send(
                        Method::Post,
                        "/Request/movie",
                        Some(Value::Object(body).to_string()),
                    )
                    .await?;
                let id = match self.made(&response) {
                    Ok(id) => id,
                    Err(why) => return self.unfiled(&ask, &response, why).await,
                };
                let waiting = films(self)
                    .await?
                    .iter()
                    .find(|film| film.id == id)
                    .is_none_or(|film| !film.approved);
                Ok(Asked {
                    request: id,
                    waiting,
                })
            }
            Kind::Tv => {
                body.insert("requestAll".to_owned(), json!(wish.seasons.is_empty()));
                body.insert("latestSeason".to_owned(), json!(false));
                body.insert("firstSeason".to_owned(), json!(false));
                body.insert(
                    "seasons".to_owned(),
                    self.seasons_of(number, &wish.seasons).await?,
                );
                let response = self
                    .send_v2(
                        Method::Post,
                        "/Requests/tv",
                        Some(Value::Object(body).to_string()),
                    )
                    .await?;
                let id = match self.made(&response) {
                    Ok(id) => id,
                    Err(why) => return self.unfiled(&ask, &response, why).await,
                };
                let _ = self.unsent_sent_on(&ask).await;
                let waiting = seasons(self)
                    .await?
                    .iter()
                    .find(|asked| asked.id == id)
                    .is_none_or(|asked| !asked.approved);
                Ok(Asked {
                    request: id + TELEVISION,
                    waiting,
                })
            }
        }
    }
}

impl Ombi {
    /// Whether `film` stands approved at Ombi and was never sent on, which is no where it
    /// cannot be read.
    async fn film_unsent(&self, film: &FilmDetail) -> bool {
        if !film.asked.approved || film.available || film.request_id <= 0 {
            return false;
        }
        self.read::<Film>(
            &format!("/Request/movie/info/{}", film.request_id),
            "the film's request could not be read",
        )
        .await
        .is_ok_and(|request| request.never_sent())
    }

    /// What Ombi answers at `path` in its second API, or nothing where it holds nothing
    /// there.
    async fn held<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<Option<T>, Failure> {
        let response = self.send_v2(Method::Get, path, None).await?;
        if response.status == NOT_FOUND {
            return Ok(None);
        }
        let held: Option<T> = self
            .endpoint
            .decode(&response, "what Ombi holds of the title could not be read")?;
        Ok(held)
    }

    /// The number Ombi filed what it was asked under, refused in its own words where it
    /// refused.
    fn made(&self, response: &Response) -> Result<i64, Failure> {
        self.took(response)?;
        let made: Made = serde_json::from_str(&response.body).unwrap_or_default();
        if made.request_id > 0 {
            Ok(made.request_id)
        } else {
            Err(self.refused("Ombi took the request without saying what it filed it under"))
        }
    }

    /// The seasons of the series `number` named in `wanted`, with each episode Ombi holds
    /// of them, as Ombi is asked for them; none where every season is wanted.
    async fn seasons_of(&self, number: i64, wanted: &[u32]) -> Result<Value, Failure> {
        if wanted.is_empty() {
            return Ok(Value::Array(Vec::new()));
        }
        let series: SeriesDetail = self
            .held(&format!("/Search/tv/moviedb/{number}"))
            .await?
            .ok_or_else(|| self.refused("Ombi knows no series by that id"))?;
        let mut asked = Vec::new();
        for season in wanted {
            let held = series
                .season_requests
                .iter()
                .find(|held| held.season_number == *season && !held.episodes.is_empty())
                .ok_or_else(|| {
                    self.refused(&format!("Ombi knows no episode of season {season}"))
                })?;
            let episodes: Vec<Value> = held
                .episodes
                .iter()
                .map(|episode| json!({ "episodeNumber": episode.episode_number }))
                .collect();
            asked.push(json!({ "seasonNumber": season, "episodes": episodes }));
        }
        Ok(Value::Array(asked))
    }
}

fn film_detail(film: FilmDetail) -> Detail {
    let status = if film.available {
        MediaStatus::Available
    } else {
        asked_status(&film.asked)
    };
    Detail {
        title: film.title.filter(|title| !title.is_empty()),
        year: year_of(film.release_date.as_deref()),
        status,
        overview: film.overview.filter(|overview| !overview.is_empty()),
        certification: None,
        released: released(film.release_date.as_deref()),
        seasons: Vec::new(),
        poster: film.poster_path.filter(|poster| !poster.is_empty()),
    }
}

fn series_detail(series: SeriesDetail) -> Detail {
    let status = if series.fully_available {
        MediaStatus::Available
    } else if series.partly_available {
        MediaStatus::PartlyAvailable
    } else {
        asked_status(&series.asked)
    };
    let poster = series.images.and_then(|images| {
        [images.original, images.medium]
            .into_iter()
            .flatten()
            .find(|poster| !poster.is_empty())
    });
    Detail {
        title: series.title.filter(|title| !title.is_empty()),
        year: year_of(series.first_aired.as_deref()),
        status,
        overview: series.overview.filter(|overview| !overview.is_empty()),
        certification: None,
        released: released(series.first_aired.as_deref()),
        seasons: series
            .season_requests
            .iter()
            .map(|season| Season {
                number: season.season_number,
                status: season_status(&season.episodes),
            })
            .collect(),
        poster,
    }
}

/// `detail` with each of its seasons in `unsent`, the seasons of an approved request that
/// was never sent, standing as nobody's, and the series with them where no other season is
/// on its way: asking for them again is what sends them.
fn askable_again(detail: &mut Detail, unsent: &[u32]) {
    let on_its_way = |status| status == MediaStatus::Processing;
    for season in &mut detail.seasons {
        if on_its_way(season.status) && unsent.contains(&season.number) {
            season.status = MediaStatus::Unknown;
        }
    }
    let another = detail
        .seasons
        .iter()
        .any(|season| on_its_way(season.status));
    if on_its_way(detail.status) && !unsent.is_empty() && !another {
        detail.status = MediaStatus::Unknown;
    }
}

const fn asked_status(asked: &Requested) -> MediaStatus {
    if asked.approved {
        MediaStatus::Processing
    } else if asked.requested {
        MediaStatus::Pending
    } else {
        MediaStatus::Unknown
    }
}

fn season_status(episodes: &[EpisodeHeld]) -> MediaStatus {
    let available = episodes.iter().filter(|episode| episode.available).count();
    if available > 0 && available == episodes.len() {
        MediaStatus::Available
    } else if available > 0 {
        MediaStatus::PartlyAvailable
    } else {
        asked_status(&Requested {
            approved: episodes.iter().any(|episode| episode.approved),
            requested: episodes.iter().any(|episode| episode.requested),
        })
    }
}

/// The id Ombi knows a title by, as a number.
fn numbered(id: &str) -> Option<i64> {
    id.parse().ok().filter(|number| *number > 0)
}

/// The year a date Ombi wrote falls in.
fn year_of(date: Option<&str>) -> Option<u16> {
    date?.get(..4)?.parse().ok().filter(|year| *year > 0)
}

/// Whether the day a date Ombi wrote names has come.
fn released(date: Option<&str>) -> bool {
    date.and_then(|date| date.get(..10))
        .and_then(|day| Instant::from_service_text(&format!("{day}T00:00:00")))
        .is_some_and(|day| day <= Instant::of(SystemTime::now()))
}

/// `term` as one segment of a path.
fn encoded(term: &str) -> String {
    term.bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || KEPT.contains(&byte) {
                char::from(byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

#[cfg(test)]
mod tests;
