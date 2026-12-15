//! What the household may ask for and what becomes of one request: Ombi's default roles
//! and limits for the members it imports, written onto every member still under them
//! whenever they change, each member's own, and its approve and deny.
//!
//! Ombi counts films one to a request and television one to an episode, over a day, a
//! calendar week or a calendar month, which are the only periods it is told.

use async_trait::async_trait;
use lemonfiber_ports::http::Method;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{Approving, Asking, Failure, Headroom, Holding, Left, Quota};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::members::{
    self, holds, rewritten, set, ADMIN, JELLYFIN_USER, NO_SUCH_ACCOUNT, ROLELESS, USERS,
};
use super::records::filed;
use super::{Ombi, USER_MANAGEMENT};

const AUTO_APPROVE_FILMS: &str = "AutoApproveMovie";

const AUTO_APPROVE_SERIES: &str = "AutoApproveTv";

const REQUEST_FILMS: &str = "RequestMovie";

const REQUEST_SERIES: &str = "RequestTv";

/// Every role that lets an account ask for anything, in the order their bits are kept.
const ASKING: [&str; 8] = [
    REQUEST_FILMS,
    REQUEST_SERIES,
    "RequestMusic",
    "Request4KMovie",
    AUTO_APPROVE_FILMS,
    AUTO_APPROVE_SERIES,
    "AutoApproveMusic",
    "AutoApprove4KMovie",
];

/// The periods Ombi counts over, by the number it files each under, and their days.
const PERIODS: [(u64, u32); 3] = [(0, 1), (1, 7), (2, 30)];

const DEFAULT_ROLES: &str = "defaultRoles";

const FILM_LIMIT: &str = "movieRequestLimit";

const FILM_PERIOD: &str = "movieRequestLimitType";

const EPISODE_LIMIT: &str = "episodeRequestLimit";

const EPISODE_PERIOD: &str = "episodeRequestLimitType";

const NO_PERIOD: &str = "Ombi counts requests over one day, seven or thirty, and no other";

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Counted {
    #[serde(default)]
    has_limit: bool,
    #[serde(default)]
    limit: u32,
    #[serde(default)]
    remaining: u32,
}

#[async_trait]
impl Approving for Ombi {
    async fn asking(&self) -> Result<Asking, Failure> {
        let settings: Value = self
            .read(
                USER_MANAGEMENT,
                "what the household may ask for could not be read",
            )
            .await?;
        Ok(asking_of(&settings))
    }

    async fn set_asking(&self, asking: &Asking) -> Result<(), Failure> {
        let mut settings: Value = self
            .read(
                USER_MANAGEMENT,
                "what the household may ask for could not be read",
            )
            .await?;
        let before = asking_of(&settings);
        let Some(fields) = settings.as_object_mut() else {
            return Err(self.refused("what the household may ask for is not in the shape expected"));
        };
        let mut roles: Vec<Value> = fields
            .get(DEFAULT_ROLES)
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .filter(|role| {
                role.as_str()
                    .is_none_or(|role| role != AUTO_APPROVE_FILMS && role != AUTO_APPROVE_SERIES)
            })
            .collect();
        if asking.approves_own {
            roles.extend([AUTO_APPROVE_FILMS, AUTO_APPROVE_SERIES].map(Value::from));
        }
        fields.insert(DEFAULT_ROLES.to_owned(), Value::Array(roles));
        limited(self, fields, asking.quota)?;
        self.written(Method::Post, USER_MANAGEMENT, &settings)
            .await?;
        let held: Vec<Value> = self
            .read(USERS, "the accounts Ombi holds could not be read")
            .await?;
        for mut member in following(held, &before) {
            limited(self, &mut member, asking.quota)?;
            if let Some(claims) = member.get_mut("claims").and_then(Value::as_array_mut) {
                let films = asking.approves_own && holds(claims, REQUEST_FILMS);
                let series = asking.approves_own && holds(claims, REQUEST_SERIES);
                set(claims, AUTO_APPROVE_FILMS, films);
                set(claims, AUTO_APPROVE_SERIES, series);
            }
            rewritten(self, member).await?;
        }
        Ok(())
    }

    async fn left(&self, id: &str) -> Result<Headroom, Failure> {
        let account = members::user(self, id)
            .await?
            .ok_or_else(|| self.refused(NO_SUCH_ACCOUNT))?;
        Ok(Headroom {
            films: counted(&account, "movieRequestQuota", FILM_PERIOD),
            television: counted(&account, "episodeRequestQuota", EPISODE_PERIOD),
        })
    }

    async fn set_quota(&self, id: &str, quota: Option<Quota>) -> Result<(), Failure> {
        let quota = match quota {
            Some(quota) => Some(quota),
            None => {
                let settings: Value = self
                    .read(
                        USER_MANAGEMENT,
                        "what the household may ask for could not be read",
                    )
                    .await?;
                quota_of(&settings)
            }
        };
        let mut account = members::user(self, id)
            .await?
            .ok_or_else(|| self.refused(NO_SUCH_ACCOUNT))?;
        limited(self, &mut account, quota)?;
        rewritten(self, account).await
    }

    async fn approves_own(&self, id: &str, may: bool) -> Result<(), Failure> {
        members::with_roles(self, id, |claims| {
            set(claims, AUTO_APPROVE_FILMS, may);
            set(claims, AUTO_APPROVE_SERIES, may);
        })
        .await
    }

    async fn decide(&self, request: i64, approve: bool) -> Result<(), Failure> {
        let (kind, id) =
            filed(request).ok_or_else(|| self.refused("Ombi files no request by that number"))?;
        let (path, method, body) = match (kind, approve) {
            (Kind::Movies, true) => (
                "/Request/movie/approve",
                Method::Post,
                json!({ "id": id, "is4K": false }),
            ),
            (Kind::Movies, false) => (
                "/Request/movie/deny",
                Method::Put,
                json!({ "id": id, "is4K": false, "reason": "" }),
            ),
            (Kind::Tv, true) => ("/Request/tv/approve", Method::Post, json!({ "id": id })),
            (Kind::Tv, false) => (
                "/Request/tv/deny",
                Method::Put,
                json!({ "id": id, "reason": "" }),
            ),
        };
        self.written(method, path, &body).await
    }

    async fn hold_requests(&self, id: &str) -> Result<Holding, Failure> {
        let Some(mut account) = members::user(self, id).await? else {
            return Ok(Holding::default());
        };
        let Some(claims) = account.get_mut("claims").and_then(Value::as_array_mut) else {
            return Err(self.refused(ROLELESS));
        };
        if holds(claims, ADMIN) {
            return Ok(Holding::default());
        }
        let mut taken = 0_u64;
        for (bit, role) in ASKING.into_iter().enumerate() {
            if holds(claims, role) {
                taken |= 1 << bit;
                set(claims, role, false);
            }
        }
        if taken == 0 {
            return Ok(Holding::default());
        }
        rewritten(self, account).await?;
        Ok(Holding { taken })
    }

    async fn release_requests(&self, id: &str, holding: Holding) -> Result<(), Failure> {
        if !holding.anything() {
            return Ok(());
        }
        let Some(mut account) = members::user(self, id).await? else {
            return Ok(());
        };
        let Some(claims) = account.get_mut("claims").and_then(Value::as_array_mut) else {
            return Err(self.refused(ROLELESS));
        };
        for (bit, role) in ASKING.into_iter().enumerate() {
            if holding.taken & (1 << bit) != 0 {
                set(claims, role, true);
            }
        }
        rewritten(self, account).await
    }
}

/// What the household may ask for, as `settings` hold it.
fn asking_of(settings: &Value) -> Asking {
    let roles: Vec<&str> = settings
        .get(DEFAULT_ROLES)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    Asking {
        approves_own: roles.contains(&AUTO_APPROVE_FILMS) && roles.contains(&AUTO_APPROVE_SERIES),
        quota: quota_of(settings),
    }
}

/// Each account in `held` still under the household's setting `before`: imported from
/// Jellyfin, no administrator, allowed to ask for something, and holding the household's
/// quota and approval rather than an arrangement of its own.
fn following(held: Vec<Value>, before: &Asking) -> Vec<Map<String, Value>> {
    held.into_iter()
        .filter(|account| follows(account, before))
        .filter_map(|account| match account {
            Value::Object(fields) => Some(fields),
            _ => None,
        })
        .collect()
}

fn follows(account: &Value, before: &Asking) -> bool {
    let Some(claims) = account.get("claims").and_then(Value::as_array) else {
        return false;
    };
    account.get("userType").and_then(Value::as_u64) == Some(u64::from(JELLYFIN_USER))
        && !holds(claims, ADMIN)
        && (holds(claims, REQUEST_FILMS) || holds(claims, REQUEST_SERIES))
        && holds(claims, AUTO_APPROVE_FILMS) == before.approves_own
        && holds(claims, AUTO_APPROVE_SERIES) == before.approves_own
        && quota_of(account) == before.quota
}

/// The quota `fields` hold: films and episodes alike, over the period films are counted
/// over, or none where films are not limited.
fn quota_of(fields: &Value) -> Option<Quota> {
    let requests = fields
        .get(FILM_LIMIT)
        .and_then(Value::as_u64)
        .and_then(|limit| u32::try_from(limit).ok())
        .filter(|limit| *limit > 0)?;
    Some(Quota {
        requests,
        days: days_of(fields.get(FILM_PERIOD)),
    })
}

/// `quota` written into `fields` as Ombi holds one: the same number of films and of
/// episodes, over the same period; nought for each where there is none.
fn limited(
    ombi: &Ombi,
    fields: &mut Map<String, Value>,
    quota: Option<Quota>,
) -> Result<(), Failure> {
    let (requests, period) = match quota {
        Some(quota) => {
            let period = PERIODS
                .into_iter()
                .find(|(_, days)| *days == quota.days)
                .map(|(period, _)| period)
                .ok_or_else(|| ombi.refused(NO_PERIOD))?;
            (quota.requests, Some(period))
        }
        None => (0, None),
    };
    fields.insert(FILM_LIMIT.to_owned(), Value::from(requests));
    fields.insert(EPISODE_LIMIT.to_owned(), Value::from(requests));
    if let Some(period) = period {
        fields.insert(FILM_PERIOD.to_owned(), Value::from(period));
        fields.insert(EPISODE_PERIOD.to_owned(), Value::from(period));
    }
    Ok(())
}

/// The days of the period Ombi files under `period`, a week where it files none it names.
fn days_of(period: Option<&Value>) -> u32 {
    let period = period.and_then(Value::as_u64);
    PERIODS
        .into_iter()
        .find(|(filed, _)| Some(*filed) == period)
        .map_or(7, |(_, days)| days)
}

/// What `account` has left of what Ombi counts under `quota`, over the period it files
/// under `period`.
fn counted(account: &Map<String, Value>, quota: &str, period: &str) -> Left {
    let counted = account
        .get(quota)
        .cloned()
        .and_then(|counted| serde_json::from_value::<Counted>(counted).ok())
        .unwrap_or_default();
    if !counted.has_limit {
        return Left::default();
    }
    Left {
        limit: Some(counted.limit),
        used: counted.limit.saturating_sub(counted.remaining),
        days: Some(days_of(account.get(period))),
    }
}

#[cfg(test)]
mod tests;
