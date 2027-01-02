//! The household's requests as Ombi records them: each film, and each season request of a
//! series, numbered apart by [`TELEVISION`].

use std::collections::BTreeMap;

use lemonfiber_ports::instant::Instant;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{Failure, HouseholdRequest, MediaStatus, RequestStatus};
use serde::Deserialize;

use super::{members, Ombi, ACTING_AS, TELEVISION};

pub(super) const FILMS: &str = "/Request/movie";

pub(super) const SERIES: &str = "/Request/tv";

/// Who asked, as much of Ombi's record of them as is read: never the tokens beside it.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Requester {
    #[serde(default)]
    id: String,
    #[serde(default)]
    user_type: u8,
    #[serde(default)]
    user_name: String,
    #[serde(default)]
    alias: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Film {
    #[serde(default)]
    pub(super) id: i64,
    #[serde(default)]
    requested_date: Option<String>,
    #[serde(default)]
    pub(super) approved: bool,
    #[serde(default)]
    available: bool,
    #[serde(default)]
    denied: Option<bool>,
    #[serde(default)]
    pub(super) the_movie_db_id: i64,
    /// When Ombi began to send it, in the year one where it never did.
    #[serde(default)]
    pub(super) marked_as_approved: Option<String>,
    #[serde(default)]
    requested_user: Option<Requester>,
    #[serde(default)]
    requested_by_alias: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Series {
    #[serde(default)]
    pub(super) external_provider_id: i64,
    #[serde(default)]
    pub(super) child_requests: Vec<Seasons>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Seasons {
    #[serde(default)]
    pub(super) id: i64,
    #[serde(default)]
    requested_date: Option<String>,
    #[serde(default)]
    pub(super) approved: bool,
    #[serde(default)]
    available: bool,
    #[serde(default)]
    denied: Option<bool>,
    #[serde(default)]
    requested_user: Option<Requester>,
    #[serde(default)]
    requested_by_alias: Option<String>,
    #[serde(default)]
    season_requests: Vec<Season>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Season {
    #[serde(default)]
    season_number: u32,
    #[serde(default)]
    episodes: Vec<Episode>,
}

#[derive(Deserialize)]
struct Episode {
    #[serde(default)]
    available: bool,
}

/// Every request the household made, films first.
pub(super) async fn requests(ombi: &Ombi) -> Result<Vec<HouseholdRequest>, Failure> {
    let films = films(ombi).await?;
    let series = series(ombi).await?;
    let identities = members::identities(ombi).await?;
    let mut requests: Vec<HouseholdRequest> = films
        .into_iter()
        .map(|film| film.into_request(&identities))
        .collect();
    for one in series {
        let title = (one.external_provider_id > 0).then(|| one.external_provider_id.to_string());
        requests.extend(
            one.child_requests
                .into_iter()
                .map(|seasons| seasons.into_request(title.clone(), &identities)),
        );
    }
    Ok(requests)
}

/// The film requests Ombi records.
pub(super) async fn films(ombi: &Ombi) -> Result<Vec<Film>, Failure> {
    ombi.read(FILMS, "the household's film requests could not be read")
        .await
}

/// The series Ombi records requests for, each with its season requests.
pub(super) async fn series(ombi: &Ombi) -> Result<Vec<Series>, Failure> {
    ombi.read(SERIES, "the household's series requests could not be read")
        .await
}

/// The season requests Ombi records.
pub(super) async fn seasons(ombi: &Ombi) -> Result<Vec<Seasons>, Failure> {
    Ok(series(ombi)
        .await?
        .into_iter()
        .flat_map(|one| one.child_requests)
        .collect())
}

/// What kind of request `number` is, and the number Ombi files it under.
pub(super) fn filed(number: i64) -> Option<(Kind, i64)> {
    let own = |id: i64| (1..=i64::from(i32::MAX)).contains(&id).then_some(id);
    if number >= TELEVISION {
        own(number - TELEVISION).map(|id| (Kind::Tv, id))
    } else {
        own(number).map(|id| (Kind::Movies, id))
    }
}

impl Film {
    /// Whether it was denied or is here.
    pub(super) fn ended(&self) -> bool {
        self.available || self.denied == Some(true)
    }

    /// When it was asked for.
    pub(super) fn made(&self) -> Option<Instant> {
        made(self.requested_date.as_deref())
    }

    /// Whether `member` asked for it, or the adapter's own account where there is none.
    pub(super) fn asked_by(&self, member: Option<&str>) -> bool {
        is_by(self.requested_user.as_ref(), member)
    }

    fn into_request(self, identities: &BTreeMap<String, String>) -> HouseholdRequest {
        let made = self.made();
        let (member, member_id) =
            asked_by(self.requested_user, self.requested_by_alias, identities);
        HouseholdRequest {
            id: self.id,
            made,
            member,
            member_id,
            kind: Some(Kind::Movies),
            title_id: (self.the_movie_db_id > 0).then(|| self.the_movie_db_id.to_string()),
            item: None,
            arrived: None,
            shelf_id: None,
            request_status: Some(request_status(self.approved, self.available, self.denied)),
            media_status: Some(media_status(
                self.approved,
                self.available,
                false,
                self.denied,
            )),
        }
    }
}

impl Seasons {
    /// Whether it was denied or all of it is here.
    pub(super) fn ended(&self) -> bool {
        self.available || self.denied == Some(true)
    }

    /// When it was asked for.
    pub(super) fn made(&self) -> Option<Instant> {
        made(self.requested_date.as_deref())
    }

    /// Whether `member` asked for it, or the adapter's own account where there is none.
    pub(super) fn asked_by(&self, member: Option<&str>) -> bool {
        is_by(self.requested_user.as_ref(), member)
    }

    /// The number of each season it asks for.
    pub(super) fn numbers(&self) -> impl Iterator<Item = u32> + '_ {
        self.season_requests
            .iter()
            .map(|season| season.season_number)
    }

    fn into_request(
        self,
        title_id: Option<String>,
        identities: &BTreeMap<String, String>,
    ) -> HouseholdRequest {
        let partly = self
            .season_requests
            .iter()
            .flat_map(|season| &season.episodes)
            .any(|episode| episode.available);
        let made = self.made();
        let (member, member_id) =
            asked_by(self.requested_user, self.requested_by_alias, identities);
        HouseholdRequest {
            id: self.id + TELEVISION,
            made,
            member,
            member_id,
            kind: Some(Kind::Tv),
            title_id,
            item: None,
            arrived: None,
            shelf_id: None,
            request_status: Some(request_status(self.approved, self.available, self.denied)),
            media_status: Some(media_status(
                self.approved,
                self.available,
                partly,
                self.denied,
            )),
        }
    }
}

/// When a request dated `date` was made.
fn made(date: Option<&str>) -> Option<Instant> {
    date.and_then(Instant::from_service_text)
}

/// Whether `requester` is `member`, or the adapter's own account where there is none.
fn is_by(requester: Option<&Requester>, member: Option<&str>) -> bool {
    requester.is_some_and(|requester| match member {
        Some(member) => requester.id == member,
        None => requester.user_name == ACTING_AS,
    })
}

/// The name a request's member is shown under, and their Jellyfin id where they asked as
/// an account Ombi imported from Jellyfin.
fn asked_by(
    requester: Option<Requester>,
    alias: Option<String>,
    identities: &BTreeMap<String, String>,
) -> (String, Option<String>) {
    let Some(requester) = requester else {
        return (alias.unwrap_or_default(), None);
    };
    let id = (requester.user_type == members::JELLYFIN_USER)
        .then(|| identities.get(&requester.id).cloned())
        .flatten();
    let shown = requester
        .alias
        .filter(|alias| !alias.is_empty())
        .unwrap_or(requester.user_name);
    (shown, id)
}

const fn request_status(approved: bool, available: bool, denied: Option<bool>) -> RequestStatus {
    if matches!(denied, Some(true)) {
        RequestStatus::Declined
    } else if available {
        RequestStatus::Completed
    } else if approved {
        RequestStatus::Approved
    } else {
        RequestStatus::Pending
    }
}

const fn media_status(
    approved: bool,
    available: bool,
    partly: bool,
    denied: Option<bool>,
) -> MediaStatus {
    if available {
        MediaStatus::Available
    } else if partly {
        MediaStatus::PartlyAvailable
    } else if matches!(denied, Some(true)) {
        MediaStatus::Unknown
    } else if approved {
        MediaStatus::Processing
    } else {
        MediaStatus::Pending
    }
}

#[cfg(test)]
mod tests;
