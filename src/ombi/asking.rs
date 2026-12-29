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

pub(super) const REQUEST_FILMS: &str = "RequestMovie";

pub(super) const REQUEST_SERIES: &str = "RequestTv";

/// Each role that approves what a member asks for, with the role that lets them ask for
/// that kind.
const APPROVING: [(&str, &str); 2] = [
    (AUTO_APPROVE_FILMS, REQUEST_FILMS),
    (AUTO_APPROVE_SERIES, REQUEST_SERIES),
];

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

/// The bit of a [`Holding`] past every role's, set where the member held back was under
/// the household's setting.
const FOLLOWED: u64 = 1 << ASKING.len();

/// The period Ombi counts an account over where it holds none of its own.
pub(super) const WEEK: u64 = 1;

/// The periods Ombi counts over, by the number it files each under, and their days.
const PERIODS: [(u64, u32); 3] = [(0, 1), (WEEK, 7), (2, 30)];

pub(super) const DEFAULT_ROLES: &str = "defaultRoles";

const FILM_LIMIT: &str = "movieRequestLimit";

pub(super) const FILM_PERIOD: &str = "movieRequestLimitType";

const EPISODE_LIMIT: &str = "episodeRequestLimit";

pub(super) const EPISODE_PERIOD: &str = "episodeRequestLimitType";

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
        let held: Vec<Value> = self
            .read(USERS, "the accounts Ombi holds could not be read")
            .await?;
        for member in following(held, &before) {
            rewritten(self, under(self, member, asking)?).await?;
        }
        self.written(Method::Post, USER_MANAGEMENT, &settings).await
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
        let quota = if quota.is_some() {
            quota
        } else {
            let settings: Value = self
                .read(
                    USER_MANAGEMENT,
                    "what the household may ask for could not be read",
                )
                .await?;
            settings.as_object().and_then(quota_of)
        };
        let mut account = members::user(self, id)
            .await?
            .ok_or_else(|| self.refused(NO_SUCH_ACCOUNT))?;
        limited(self, &mut account, quota)?;
        rewritten(self, account).await
    }

    async fn approves_own(&self, id: &str, may: bool) -> Result<(), Failure> {
        members::with_roles(self, id, &|claims| {
            let may = may
                && APPROVING
                    .iter()
                    .any(|(_, kind)| holds(claims.as_slice(), kind));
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

    async fn may_ask(&self, id: &str) -> Result<Holding, Failure> {
        let taking = taking(self, id).await?;
        Ok(taking.map_or_else(Holding::default, |(_, holding)| holding))
    }

    async fn hold_requests(&self, id: &str) -> Result<Holding, Failure> {
        let Some((mut account, holding)) = taking(self, id).await? else {
            return Ok(Holding::default());
        };
        if let Some(claims) = account.get_mut("claims").and_then(Value::as_array_mut) {
            for (bit, role) in ASKING.into_iter().enumerate() {
                if holding.taken & (1 << bit) != 0 {
                    set(claims, role, false);
                }
            }
        }
        rewritten(self, account).await?;
        Ok(holding)
    }

    async fn release_requests(&self, id: &str, holding: Holding) -> Result<(), Failure> {
        if !holding.anything() {
            return Ok(());
        }
        let household = if holding.taken & FOLLOWED == 0 {
            None
        } else {
            Some(self.asking().await?)
        };
        let Some(mut account) = members::user(self, id).await? else {
            return Ok(());
        };
        let following = household.filter(|household| follows(&account, household));
        let Some(claims) = account.get_mut("claims").and_then(Value::as_array_mut) else {
            return Err(self.refused(ROLELESS));
        };
        for (bit, role) in ASKING.into_iter().enumerate() {
            if holding.taken & (1 << bit) != 0 {
                set(claims, role, true);
            }
        }
        if let Some(household) = following {
            account = under(self, account, &household)?;
            if let Some(claims) = account.get_mut("claims").and_then(Value::as_array_mut) {
                for (approving, _) in APPROVING {
                    if holding.taken & taken_by(approving) == 0 {
                        set(claims, approving, false);
                    }
                }
            }
        }
        rewritten(self, account).await
    }
}

/// The account `id` and what taking its asking away takes from it: nothing where Ombi holds
/// no such account, it is an administrator's, or it may ask for nothing.
async fn taking(ombi: &Ombi, id: &str) -> Result<Option<(Map<String, Value>, Holding)>, Failure> {
    let Some(account) = members::user(ombi, id).await? else {
        return Ok(None);
    };
    let Some(claims) = account.get("claims").and_then(Value::as_array) else {
        return Err(ombi.refused(ROLELESS));
    };
    if holds(claims, ADMIN) {
        return Ok(None);
    }
    let mut taken = ASKING
        .into_iter()
        .enumerate()
        .filter(|(_, role)| holds(claims, role))
        .fold(0_u64, |taken, (bit, _)| taken | 1 << bit);
    if taken == 0 {
        return Ok(None);
    }
    if ombi
        .asking()
        .await
        .is_ok_and(|household| follows(&account, &household))
    {
        taken |= FOLLOWED;
    }
    Ok(Some((account, Holding { taken })))
}

/// The bit of a [`Holding`] that records `role` taken, or none where it records no such role.
fn taken_by(role: &str) -> u64 {
    ASKING
        .iter()
        .position(|one| *one == role)
        .map_or(0, |bit| 1 << bit)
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
        quota: settings.as_object().and_then(quota_of),
    }
}

/// Each account in `held` still under the household's setting `before`.
fn following(held: Vec<Value>, before: &Asking) -> Vec<Map<String, Value>> {
    held.into_iter()
        .filter_map(|account| match account {
            Value::Object(fields) if follows(&fields, before) => Some(fields),
            _ => None,
        })
        .collect()
}

/// Whether `account` is under the household's setting `before`: imported from Jellyfin,
/// no administrator, and holding the household's quota and the approval it grants rather
/// than an arrangement of its own.
fn follows(account: &Map<String, Value>, before: &Asking) -> bool {
    let Some(claims) = account.get("claims").and_then(Value::as_array) else {
        return false;
    };
    account.get("userType").and_then(Value::as_u64) == Some(u64::from(JELLYFIN_USER))
        && !holds(claims, ADMIN)
        && APPROVING.into_iter().all(|(approving, asking)| {
            holds(claims, approving) == (before.approves_own && holds(claims, asking))
        })
        && limits(before.quota).is_some_and(|limits| {
            limits
                .into_iter()
                .all(|(field, value)| held_number(account, field) == value)
        })
}

/// The number `account` holds under `field`, read as Ombi reads it where it holds none:
/// no limit, counted by the week.
fn held_number(account: &Map<String, Value>, field: &str) -> u64 {
    let unset = if field == FILM_PERIOD || field == EPISODE_PERIOD {
        WEEK
    } else {
        0
    };
    account.get(field).and_then(Value::as_u64).unwrap_or(unset)
}

/// `account` put under the household's setting `asking`: its quota, and approving their
/// own for each kind it may ask for where the household approves its own.
fn under(
    ombi: &Ombi,
    mut account: Map<String, Value>,
    asking: &Asking,
) -> Result<Map<String, Value>, Failure> {
    limited(ombi, &mut account, asking.quota)?;
    if let Some(claims) = account.get_mut("claims").and_then(Value::as_array_mut) {
        for (approving, kind) in APPROVING {
            let granted = asking.approves_own && holds(claims, kind);
            set(claims, approving, granted);
        }
    }
    Ok(account)
}

/// The quota `fields` hold: films and episodes alike, over the period films are counted
/// over, or none where films are not limited.
fn quota_of(fields: &Map<String, Value>) -> Option<Quota> {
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

/// `quota` written into `fields` as Ombi holds one.
fn limited(
    ombi: &Ombi,
    fields: &mut Map<String, Value>,
    quota: Option<Quota>,
) -> Result<(), Failure> {
    for (field, value) in limits(quota).ok_or_else(|| ombi.refused(NO_PERIOD))? {
        fields.insert(field.to_owned(), Value::from(value));
    }
    Ok(())
}

/// Each field Ombi holds `quota` in, with its number: the same number of films and of
/// episodes over the same period, nought for each where there is none; nothing where
/// Ombi counts over no such period.
fn limits(quota: Option<Quota>) -> Option<Vec<(&'static str, u64)>> {
    let Some(quota) = quota else {
        return Some(vec![(FILM_LIMIT, 0), (EPISODE_LIMIT, 0)]);
    };
    let period = PERIODS
        .into_iter()
        .find(|(_, days)| *days == quota.days)
        .map(|(period, _)| period)?;
    let requests = u64::from(quota.requests);
    Some(vec![
        (FILM_LIMIT, requests),
        (EPISODE_LIMIT, requests),
        (FILM_PERIOD, period),
        (EPISODE_PERIOD, period),
    ])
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
