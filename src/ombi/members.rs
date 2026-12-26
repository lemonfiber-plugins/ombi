//! The household as Ombi holds it: each member imported from Jellyfin, told apart from
//! Jellyfin's own accounts by the name Jellyfin gives them, read through the key Ombi
//! holds there. Ombi's import is off but while it brings in the accounts lemonfiber
//! names, and every Jellyfin account is barred from it but those.
//! Each account it makes may ask for films and series: whoever lemonfiber links may ask.

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::Failure;
use serde::Deserialize;
use serde_json::{Map, Value};
use tokio::time::Instant;

use super::asking::{
    DEFAULT_ROLES, EPISODE_PERIOD, FILM_PERIOD, REQUEST_FILMS, REQUEST_SERIES, WEEK,
};
use super::{Ombi, USER_MANAGEMENT};
use crate::adapter::ANSWERED_WITHIN;

pub(super) const USERS: &str = "/Identity/Users";

pub(super) const NO_SUCH_ACCOUNT: &str = "that is not an account Ombi holds";

pub(super) const ROLELESS: &str = "Ombi's account holds no roles";

const IDENTITY: &str = "/Identity";

const JELLYFIN_USERS: &str = "/Jellyfin/users";

const IMPORT: &str = "/Job/jellyfinuserimporter";

/// How Ombi marks an account it imported from Jellyfin.
pub(super) const JELLYFIN_USER: u8 = 5;

pub(super) const ADMIN: &str = "Admin";

/// The roles that let an account ask for films and for series.
const REQUESTING: [&str; 2] = [REQUEST_FILMS, REQUEST_SERIES];

/// Whether Ombi's import is on, among how it imports its accounts.
const IMPORT_ON: &str = "importJellyfinUsers";

const AUTO_APPROVE: [&str; 2] = ["AutoApproveMovie", "AutoApproveTv"];

/// How long an import is left alone before each look for the accounts it brings in: each
/// look reads the database it writes.
const LOOKED_FOR: Duration = Duration::from_secs(1);

/// How many times they are looked for before the import is asked for again.
const LOOKS_AN_ASKING: u32 = 2;

/// What an operation keeps of its time to close the import again and answer.
const CLOSED_WITHIN: Duration = Duration::from_secs(2);

/// How long an import is asked for and looked for.
const IMPORTED_WITHIN: Duration = ANSWERED_WITHIN.saturating_sub(CLOSED_WITHIN);

const IDENTITY_DIGITS: usize = 32;

const IDENTITY_DASHES: usize = 4;

/// One account Ombi holds.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Member {
    #[serde(default)]
    pub(super) id: String,
    #[serde(default)]
    pub(super) user_name: String,
    #[serde(default)]
    pub(super) user_type: u8,
    #[serde(default)]
    pub(super) claims: Vec<Claim>,
}

/// One of Ombi's roles, and whether an account holds it.
#[derive(Debug, Clone, Deserialize)]
pub(super) struct Claim {
    #[serde(default)]
    pub(super) value: String,
    #[serde(default)]
    pub(super) enabled: bool,
}

impl Member {
    pub(super) fn holds(&self, role: &str) -> bool {
        self.claims
            .iter()
            .any(|claim| claim.enabled && claim.value == role)
    }

    /// Whether this member may ask for films and for series.
    fn may_ask(&self) -> bool {
        self.holds(ADMIN) || REQUESTING.into_iter().all(|role| self.holds(role))
    }

    /// Whether what this member asks for arrives without anybody approving it.
    pub(super) fn approves_own(&self) -> bool {
        self.holds(ADMIN) || AUTO_APPROVE.into_iter().all(|role| self.holds(role))
    }

    fn named(&self, name: &str) -> bool {
        self.user_type == JELLYFIN_USER && self.user_name.eq_ignore_ascii_case(name)
    }
}

/// One Jellyfin account, as Ombi reads them with the key it holds there.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Account {
    #[serde(default)]
    pub(super) id: String,
    #[serde(default)]
    pub(super) username: String,
}

/// Every account Ombi holds.
pub(super) async fn held(ombi: &Ombi) -> Result<Vec<Member>, Failure> {
    ombi.read(USERS, "the accounts Ombi holds could not be read")
        .await
}

/// Every Jellyfin account, as Ombi reads them.
pub(super) async fn accounts(ombi: &Ombi) -> Result<Vec<Account>, Failure> {
    ombi.read(
        JELLYFIN_USERS,
        "Jellyfin's accounts could not be read through Ombi",
    )
    .await
}

/// The owner, the Jellyfin account named `username`, imported as Ombi's administrator.
pub(super) async fn owner(ombi: &Ombi, username: &str) -> Result<(), Failure> {
    let accounts = accounts(ombi).await?;
    let Some(owner) = accounts
        .iter()
        .find(|account| account.username.eq_ignore_ascii_case(username))
    else {
        return Err(ombi.refused("Jellyfin holds no account by the owner's name"));
    };
    let imported = imported(ombi, &accounts, std::slice::from_ref(&owner.id)).await?;
    for member in imported.iter().filter(|member| !member.holds(ADMIN)) {
        with_roles(ombi, &member.id, &|claims| {
            set(claims, ADMIN, true);
        })
        .await?;
    }
    Ok(())
}

/// An account in Ombi for each of `members`, by their Jellyfin ids.
pub(super) async fn link(ombi: &Ombi, members: &[String]) -> Result<(), Failure> {
    if members.is_empty() {
        return Ok(());
    }
    let accounts = accounts(ombi).await?;
    imported(ombi, &accounts, members).await.map(|_| ())
}

/// The Jellyfin id of each account Ombi imported from Jellyfin, by Ombi's id for it.
pub(super) async fn identities(ombi: &Ombi) -> Result<BTreeMap<String, String>, Failure> {
    let accounts = accounts(ombi).await?;
    Ok(held(ombi)
        .await?
        .into_iter()
        .filter_map(|member| {
            let account = accounts
                .iter()
                .find(|account| member.named(&account.username))?;
            Some((member.id, account.id.clone()))
        })
        .collect())
}

/// The account Ombi holds for the Jellyfin account `media_server_id`, where it holds one.
pub(super) async fn member(ombi: &Ombi, media_server_id: &str) -> Result<Option<Member>, Failure> {
    if !an_identity(media_server_id) {
        return Err(ombi.refused("that is not an account the identity source names"));
    }
    let Some(account) = accounts(ombi)
        .await?
        .into_iter()
        .find(|account| same_identity(&account.id, media_server_id))
    else {
        return Ok(None);
    };
    Ok(held(ombi)
        .await?
        .into_iter()
        .find(|member| member.named(&account.username)))
}

/// Take the account `id` away, and with it everything it asked for, once Ombi's import is
/// off and bars every Jellyfin account, so that nothing brings the account back.
pub(super) async fn remove(ombi: &Ombi, id: &str) -> Result<(), Failure> {
    let path = path_of(ombi, IDENTITY, id)?;
    let accounts = accounts(ombi).await?;
    let settings = management(ombi).await?;
    closed(ombi, settings, &accounts).await?;
    let response = ombi.send(Method::Delete, &path, None).await?;
    ombi.took(&response)
}

/// `id`'s roles changed by `change`, everything else about the account left as it was.
pub(super) async fn with_roles(
    ombi: &Ombi,
    id: &str,
    change: &(dyn Fn(&mut Vec<Value>) + Sync),
) -> Result<(), Failure> {
    let Some(mut account) = user(ombi, id).await? else {
        return Err(ombi.refused(NO_SUCH_ACCOUNT));
    };
    let Some(claims) = account.get_mut("claims").and_then(Value::as_array_mut) else {
        return Err(ombi.refused(ROLELESS));
    };
    change(claims);
    rewritten(ombi, account).await
}

/// The account `id` as Ombi writes it back, where Ombi holds it: read from every account
/// it holds, because Ombi fails rather than answers when asked for one it does not.
pub(super) async fn user(ombi: &Ombi, id: &str) -> Result<Option<Map<String, Value>>, Failure> {
    if !an_identity(id) {
        return Err(ombi.refused(NO_SUCH_ACCOUNT));
    }
    let accounts: Vec<Value> = ombi
        .read(USERS, "the accounts Ombi holds could not be read")
        .await?;
    Ok(accounts.into_iter().find_map(|account| match account {
        Value::Object(fields) if fields.get("id").and_then(Value::as_str) == Some(id) => {
            Some(fields)
        }
        _ => None,
    }))
}

/// `account` written back as Ombi holds it now.
pub(super) async fn rewritten(ombi: &Ombi, account: Map<String, Value>) -> Result<(), Failure> {
    ombi.written(Method::Put, IDENTITY, &Value::Object(account))
        .await
}

/// `role` held or not in `claims`, as Ombi lists every role with whether it is held.
pub(super) fn set(claims: &mut Vec<Value>, role: &str, enabled: bool) {
    match claims
        .iter_mut()
        .find(|claim| claim.get("value").and_then(Value::as_str) == Some(role))
    {
        Some(claim) => {
            if let Some(fields) = claim.as_object_mut() {
                fields.insert("enabled".to_owned(), Value::Bool(enabled));
            }
        }
        None => claims.push(serde_json::json!({ "value": role, "enabled": enabled })),
    }
}

/// Whether `claims` holds `role`.
pub(super) fn holds(claims: &[Value], role: &str) -> bool {
    claims.iter().any(|claim| {
        claim.get("value").and_then(Value::as_str) == Some(role)
            && claim.get("enabled").and_then(Value::as_bool) == Some(true)
    })
}

/// `base` beneath which Ombi files the account `id`, refused for an id Ombi does not make.
pub(super) fn path_of(ombi: &Ombi, base: &str, id: &str) -> Result<String, Failure> {
    if an_identity(id) {
        Ok(format!("{base}/{id}"))
    } else {
        Err(ombi.refused(NO_SUCH_ACCOUNT))
    }
}

/// The accounts in `kept`, by their Jellyfin ids, as Ombi holds them once its import has
/// brought in those it does not hold yet, with every other Jellyfin account barred; the
/// import off again after, however it went, and Ombi's own default roles back.
///
/// An account Ombi holds by its name in Jellyfin is barred too. The import writes that name
/// on each account it is let through, and ends where another read of the database meets
/// the write, before it reaches the accounts it was to make. One renamed in Jellyfin is held
/// by no such name, so it is let through and takes its new one. Where Ombi holds them all
/// nothing is imported, and an import found on is turned off.
///
/// Only an account the import made is let ask and counted as the household is: what one
/// Ombi held before may do is left as it was. An adapter stopped, or an Ombi that stops
/// answering, between the import making an account and that account being let ask leaves
/// it unable to ask in Ombi until its operator gives it `RequestMovie` and `RequestTv`.
async fn imported(
    ombi: &Ombi,
    accounts: &[Account],
    kept: &[String],
) -> Result<Vec<Member>, Failure> {
    let settings = management(ombi).await?;
    let before = held(ombi).await?;
    let (there, missing): (Vec<&Account>, Vec<&Account>) = accounts
        .iter()
        .filter(|account| kept.contains(&account.id))
        .partition(|account| before.iter().any(|member| member.named(&account.username)));
    let mut found = among(&before, &named(&there));
    if missing.is_empty() {
        if settings.get(IMPORT_ON) == Some(&Value::Bool(true)) {
            closed(ombi, settings, accounts).await?;
        }
        return Ok(found);
    }
    let periods = periods(&settings);
    let bringing: Vec<String> = missing.iter().map(|account| account.id.clone()).collect();
    let ran = async {
        barring(ombi, admitting(settings.clone()), accounts, &bringing, true).await?;
        started(ombi, &named(&missing), &before, &periods).await
    }
    .await;
    let shut = reclosed(ombi, settings, accounts).await;
    let brought = ran?;
    shut?;
    found.extend(brought);
    Ok(found)
}

/// What Jellyfin calls each of `accounts`.
fn named(accounts: &[&Account]) -> Vec<String> {
    accounts
        .iter()
        .map(|account| account.username.clone())
        .collect()
}

/// Those of the accounts named `names` among `held`.
fn among(held: &[Member], names: &[String]) -> Vec<Member> {
    names
        .iter()
        .filter_map(|name| held.iter().find(|member| member.named(name)).cloned())
        .collect()
}

/// `settings` with asking for films and for series among the roles Ombi gives each account
/// its import makes, beside the household's own: whoever lemonfiber links may ask, and
/// lemonfiber's household settings say how.
fn admitting(mut settings: Map<String, Value>) -> Map<String, Value> {
    let mut held = roles(&settings).to_vec();
    for role in REQUESTING {
        if !held.iter().any(|one| one.as_str() == Some(role)) {
            held.push(Value::from(role));
        }
    }
    settings.insert(DEFAULT_ROLES.to_owned(), Value::Array(held));
    settings
}

/// Ombi's import closed after [`admitting`] opened it from `before`: how Ombi imports read
/// again, with the roles [`admitting`] added taken back out and all else as it is now, or
/// `before` where it cannot be read.
async fn reclosed(
    ombi: &Ombi,
    before: Map<String, Value>,
    accounts: &[Account],
) -> Result<(), Failure> {
    let opened = admitting(before.clone());
    let added: Vec<&Value> = roles(&opened)
        .iter()
        .filter(|role| !roles(&before).contains(role))
        .collect();
    let settings = match management(ombi).await {
        Ok(mut now) => {
            if let Some(Value::Array(held)) = now.get_mut(DEFAULT_ROLES) {
                held.retain(|role| !added.contains(&role));
            }
            now
        }
        Err(_) => before,
    };
    closed(ombi, settings, accounts).await
}

/// The roles Ombi gives each account its import makes, as `settings` holds them.
fn roles(settings: &Map<String, Value>) -> &[Value] {
    settings
        .get(DEFAULT_ROLES)
        .and_then(Value::as_array)
        .map_or(&[], Vec::as_slice)
}

/// Each period the household counts over that Ombi's import leaves unset on an account it
/// makes, where it is other than the week Ombi reads an unset one as.
fn periods(settings: &Map<String, Value>) -> Vec<(&'static str, Value)> {
    [FILM_PERIOD, EPISODE_PERIOD]
        .into_iter()
        .filter_map(|field| {
            settings
                .get(field)
                .filter(|period| period.as_u64().is_some_and(|period| period != WEEK))
                .map(|period| (field, period.clone()))
        })
        .collect()
}

/// The account `id`, which the import made, let ask and counted over the household's
/// `periods`.
async fn admitted(ombi: &Ombi, id: &str, periods: &[(&str, Value)]) -> Result<(), Failure> {
    let Some(mut account) = user(ombi, id).await? else {
        return Err(ombi.refused(NO_SUCH_ACCOUNT));
    };
    for (field, period) in periods {
        account.insert((*field).to_owned(), period.clone());
    }
    let Some(claims) = account.get_mut("claims").and_then(Value::as_array_mut) else {
        return Err(ombi.refused(ROLELESS));
    };
    for role in REQUESTING {
        set(claims, role, true);
    }
    rewritten(ombi, account).await
}

/// The accounts named `names` once Ombi holds every one, each it did not hold `before` let
/// ask and counted over `periods`. The import runs apart from the call that starts it, says
/// nowhere that it ended, and is lost whole where one of its writes fails, so it is asked
/// for again while an account is missing: Ombi starts none beside one still running.
///
/// An account is let ask once the import that made it has had its time, before the import
/// is asked for again or refused for another that is missing.
async fn started(
    ombi: &Ombi,
    names: &[String],
    before: &[Member],
    periods: &[(&str, Value)],
) -> Result<Vec<Member>, Failure> {
    let by = Instant::now() + IMPORTED_WITHIN;
    let mut known: BTreeSet<String> = before.iter().map(|member| member.id.clone()).collect();
    let mut asked = 0;
    loop {
        let taken = ombi.send(Method::Post, IMPORT, None).await?;
        ombi.took(&taken)?;
        asked += 1;
        let mut found = Vec::new();
        for _ in 0..LOOKS_AN_ASKING {
            tokio::time::sleep(LOOKED_FOR).await;
            found = among(&held(ombi).await?, names);
            if found.len() == names.len() && found.iter().all(Member::may_ask) {
                break;
            }
        }
        for member in &found {
            if known.insert(member.id.clone()) && !(periods.is_empty() && member.may_ask()) {
                admitted(ombi, &member.id, periods).await?;
            }
        }
        if found.len() == names.len() {
            return Ok(found);
        }
        if Instant::now() >= by {
            return Err(ombi.refused(&format!(
                "Ombi was asked for its import {asked} times and holds {} of the {} accounts \
                 it was to bring in",
                found.len(),
                names.len()
            )));
        }
    }
}

/// How Ombi imports its accounts, as it holds it now.
async fn management(ombi: &Ombi) -> Result<Map<String, Value>, Failure> {
    let settings: Value = ombi
        .read(
            USER_MANAGEMENT,
            "how Ombi imports its accounts could not be read",
        )
        .await?;
    let Value::Object(fields) = settings else {
        return Err(ombi.refused("how Ombi imports its accounts is not in the shape expected"));
    };
    Ok(fields)
}

/// Ombi's import off, every Jellyfin account in `accounts` barred from it.
async fn closed(
    ombi: &Ombi,
    settings: Map<String, Value>,
    accounts: &[Account],
) -> Result<(), Failure> {
    barring(ombi, settings, accounts, &[], false).await
}

/// `settings` written with the import `on` or off, every Jellyfin account in `accounts`
/// barred from it but those in `kept`.
async fn barring(
    ombi: &Ombi,
    mut settings: Map<String, Value>,
    accounts: &[Account],
    kept: &[String],
    on: bool,
) -> Result<(), Failure> {
    let barred: Vec<Value> = accounts
        .iter()
        .filter(|account| !kept.contains(&account.id))
        .map(|account| Value::String(account.id.clone()))
        .collect();
    settings.insert(IMPORT_ON.to_owned(), Value::Bool(on));
    settings.insert("bannedJellyfinUserIds".to_owned(), Value::Array(barred));
    ombi.written(Method::Post, USER_MANAGEMENT, &Value::Object(settings))
        .await
}

/// Whether `id` is spelled as Jellyfin and Ombi spell an account: 32 hexadecimal digits,
/// with or without the four dashes.
pub(super) fn an_identity(id: &str) -> bool {
    let digits = id.bytes().filter(|byte| *byte != b'-').count();
    digits == IDENTITY_DIGITS
        && id.len() <= IDENTITY_DIGITS + IDENTITY_DASHES
        && id
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() || byte == b'-')
}

/// Whether two spellings name the same account, dashes and case aside.
fn same_identity(one: &str, other: &str) -> bool {
    let bare = |id: &str| -> String {
        id.chars()
            .filter(|letter| *letter != '-')
            .map(|letter| letter.to_ascii_lowercase())
            .collect()
    };
    bare(one) == bare(other)
}

#[cfg(test)]
mod tests;
