//! The curators Ombi hands requests to: one Sonarr for series and one Radarr for films,
//! each kept in Ombi's settings rather than in a list, so a second of a kind is refused
//! and Radarr's slot for the higher quality is left as it is found.

use lemonfiber_ports::http::Method;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{
    Endpoint, Failure, FulfilmentTarget, QualityProfile, RegisteredTarget, TargetFiling,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};

use super::identity::an_address;
use super::{curator, Ombi, NOT_AN_ADDRESS};

const FILMS_SLOT: &str = "radarr";

const WHEN_RELEASED: &str = "released";

const ENABLED: &str = "enabled";

const HOST: &str = "ip";

const PORT: &str = "port";

const BASE: &str = "subDir";

const KEY: &str = "apiKey";

const SECURE: &str = "ssl";

#[derive(Deserialize)]
struct Listed {
    #[serde(default)]
    id: u32,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    path: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tested {
    #[serde(default)]
    is_valid: bool,
    #[serde(default)]
    additional_information: Option<String>,
}

/// Where in what Ombi answers for `kind` the curator's own settings are.
const fn slot_of(kind: Kind) -> Option<&'static str> {
    match kind {
        Kind::Tv => None,
        Kind::Movies => Some(FILMS_SLOT),
    }
}

/// The fields Ombi names the quality profile and the folder of `kind` under.
const fn filing_fields(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Tv => ("qualityProfile", "rootPath"),
        Kind::Movies => ("defaultQualityProfile", "defaultRootPath"),
    }
}

/// Every curator Ombi hands requests to.
pub(super) async fn listed(ombi: &Ombi) -> Result<Vec<RegisteredTarget>, Failure> {
    let mut held = Vec::new();
    for kind in [Kind::Movies, Kind::Tv] {
        let settings = settings(ombi, kind).await?;
        if let Some(target) = slot(&settings, kind).and_then(|fields| registered(fields, kind)) {
            held.push(target);
        }
    }
    Ok(held)
}

/// `target` made the one curator of its kind, refused where Ombi hands that kind to one
/// already.
pub(super) async fn add(ombi: &Ombi, target: &FulfilmentTarget) -> Result<(), Failure> {
    held_to_an_address(ombi, &target.at)?;
    let mut settings = settings(ombi, target.kind).await?;
    let Some(fields) = slot_mut(&mut settings, target.kind) else {
        return Err(not_in_shape(ombi));
    };
    if registered(fields, target.kind).is_some() {
        return Err(ombi.refused(&format!(
            "Ombi hands {} to one {} alone, and holds one already",
            kind_named(target.kind),
            curator(target.kind)
        )));
    }
    reached_at(fields, &target.at, &target.key);
    fields.insert(ENABLED.to_owned(), Value::Bool(true));
    match target.kind {
        Kind::Tv => {
            fields.insert("seasonFolders".to_owned(), Value::Bool(true));
        }
        Kind::Movies => {
            let unset = fields
                .get("minimumAvailability")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty);
            if unset {
                fields.insert("minimumAvailability".to_owned(), json!(WHEN_RELEASED));
            }
        }
    }
    let filing = TargetFiling {
        profile: target.profile.clone(),
        folder: target.folder.clone(),
    };
    filed_as(ombi, fields, target.kind, &filing).await?;
    ombi.written(Method::Post, &path_of(target.kind), &settings)
        .await
}

/// `held` reached at `at` with `key` from now on, everything else about it kept.
pub(super) async fn moved(
    ombi: &Ombi,
    held: &RegisteredTarget,
    at: &Endpoint,
    key: &str,
) -> Result<(), Failure> {
    held_to_an_address(ombi, at)?;
    let mut settings = settings(ombi, held.kind).await?;
    let fields = holding(ombi, &mut settings, held)?;
    reached_at(fields, at, key);
    ombi.written(Method::Post, &path_of(held.kind), &settings)
        .await
}

/// The quality profile and folder `held` files requests at.
pub(super) async fn filing(ombi: &Ombi, held: &RegisteredTarget) -> Result<TargetFiling, Failure> {
    let mut settings = settings(ombi, held.kind).await?;
    let fields = holding(ombi, &mut settings, held)?;
    let (profile_field, folder_field) = filing_fields(held.kind);
    let unnamed = || {
        ombi.refused(&format!(
            "Ombi names no quality profile or root folder for its {}",
            curator(held.kind)
        ))
    };
    let profile = number(fields.get(profile_field)).ok_or_else(unnamed)?;
    let named = fields
        .get(folder_field)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let folder = match held.kind {
        Kind::Movies => named,
        Kind::Tv => {
            let id = number(fields.get(folder_field)).ok_or_else(unnamed)?;
            curator_lists(ombi, fields, held.kind, "RootFolders")
                .await?
                .into_iter()
                .find(|folder| folder.id == id)
                .and_then(|folder| folder.path)
                .ok_or_else(unnamed)?
        }
    };
    if folder.is_empty() {
        return Err(unnamed());
    }
    let name = curator_lists(ombi, fields, held.kind, "Profiles")
        .await?
        .into_iter()
        .find(|listed| listed.id == profile)
        .and_then(|listed| listed.name)
        .unwrap_or_default();
    Ok(TargetFiling {
        profile: QualityProfile { id: profile, name },
        folder,
    })
}

/// `held` filing requests at `filing` from now on.
pub(super) async fn refiled(
    ombi: &Ombi,
    held: &RegisteredTarget,
    filing: &TargetFiling,
) -> Result<(), Failure> {
    let mut settings = settings(ombi, held.kind).await?;
    let fields = holding(ombi, &mut settings, held)?;
    filed_as(ombi, fields, held.kind, filing).await?;
    ombi.written(Method::Post, &path_of(held.kind), &settings)
        .await
}

/// Whether Ombi reaches a curator of `kind` at `at` with `key`, by Ombi's own test.
pub(super) async fn tested(
    ombi: &Ombi,
    kind: Kind,
    at: &Endpoint,
    key: &str,
) -> Result<(), Failure> {
    held_to_an_address(ombi, at)?;
    let mut fields = Map::new();
    reached_at(&mut fields, at, key);
    fields.insert(ENABLED.to_owned(), Value::Bool(true));
    let response = ombi
        .send(
            Method::Post,
            &format!("/Tester/{}", curator(kind)),
            Some(Value::Object(fields).to_string()),
        )
        .await?;
    let tested: Tested = ombi
        .endpoint
        .decode(&response, "what Ombi's test found could not be read")?;
    if tested.is_valid {
        Ok(())
    } else {
        Err(ombi.refused(
            &tested
                .additional_information
                .filter(|said| !said.is_empty())
                .map_or_else(
                    || format!("Ombi could not reach the {} it was given", curator(kind)),
                    |said| format!("Ombi could not reach the {}: {said}", curator(kind)),
                ),
        ))
    }
}

fn path_of(kind: Kind) -> String {
    format!("/Settings/{}", curator(kind))
}

async fn settings(ombi: &Ombi, kind: Kind) -> Result<Value, Failure> {
    ombi.read(
        &path_of(kind),
        "the curators Ombi hands requests to could not be read",
    )
    .await
}

fn slot(settings: &Value, kind: Kind) -> Option<&Map<String, Value>> {
    match slot_of(kind) {
        Some(field) => settings.get(field),
        None => Some(settings),
    }
    .and_then(Value::as_object)
}

fn slot_mut(settings: &mut Value, kind: Kind) -> Option<&mut Map<String, Value>> {
    match slot_of(kind) {
        Some(field) => settings.get_mut(field),
        None => Some(settings),
    }
    .and_then(Value::as_object_mut)
}

/// The curator `fields` hold, where Ombi hands requests to one.
fn registered(fields: &Map<String, Value>, kind: Kind) -> Option<RegisteredTarget> {
    let host = fields.get(HOST).and_then(Value::as_str).unwrap_or_default();
    let enabled = fields.get(ENABLED).and_then(Value::as_bool) == Some(true);
    if !enabled || host.is_empty() {
        return None;
    }
    let port = fields
        .get(PORT)
        .and_then(Value::as_u64)
        .and_then(|port| u16::try_from(port).ok())
        .unwrap_or_default();
    Some(RegisteredTarget {
        id: curator(kind).to_owned(),
        at: Endpoint {
            host: host.to_owned(),
            port,
            base: fields
                .get(BASE)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
        },
        key: fields
            .get(KEY)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
        kind,
    })
}

/// The settings of the curator `held` names, refused where Ombi no longer holds it.
fn holding<'a>(
    ombi: &Ombi,
    settings: &'a mut Value,
    held: &RegisteredTarget,
) -> Result<&'a mut Map<String, Value>, Failure> {
    let gone = || {
        ombi.refused(&format!(
            "Ombi no longer holds the curator it listed as {}",
            held.id
        ))
    };
    if held.id != curator(held.kind) {
        return Err(gone());
    }
    let fields = slot_mut(settings, held.kind).ok_or_else(|| not_in_shape(ombi))?;
    if registered(fields, held.kind).is_none() {
        return Err(gone());
    }
    Ok(fields)
}

fn reached_at(fields: &mut Map<String, Value>, at: &Endpoint, key: &str) {
    fields.insert(HOST.to_owned(), json!(at.host));
    fields.insert(PORT.to_owned(), json!(at.port));
    fields.insert(BASE.to_owned(), json!(at.base));
    fields.insert(KEY.to_owned(), json!(key));
    fields.insert(SECURE.to_owned(), Value::Bool(false));
}

/// `filing` written into `fields` as Ombi files it: a series curator's folder by the id
/// Sonarr gives it, a film curator's by its path.
async fn filed_as(
    ombi: &Ombi,
    fields: &mut Map<String, Value>,
    kind: Kind,
    filing: &TargetFiling,
) -> Result<(), Failure> {
    let (profile_field, folder_field) = filing_fields(kind);
    let folder = match kind {
        Kind::Movies => filing.folder.clone(),
        Kind::Tv => curator_lists(ombi, fields, kind, "RootFolders")
            .await?
            .into_iter()
            .find(|folder| folder.path.as_deref() == Some(filing.folder.as_str()))
            .map(|folder| folder.id.to_string())
            .ok_or_else(|| {
                ombi.refused(&format!(
                    "the Sonarr Ombi hands series to holds no root folder at {}",
                    filing.folder
                ))
            })?,
    };
    fields.insert(
        profile_field.to_owned(),
        json!(filing.profile.id.to_string()),
    );
    fields.insert(folder_field.to_owned(), json!(folder));
    Ok(())
}

/// What the curator `fields` reach lists under `what`, asked through Ombi.
async fn curator_lists(
    ombi: &Ombi,
    fields: &Map<String, Value>,
    kind: Kind,
    what: &str,
) -> Result<Vec<Listed>, Failure> {
    let response = ombi
        .send(
            Method::Post,
            &format!("/{}/{what}", capitalised(curator(kind))),
            Some(Value::Object(fields.clone()).to_string()),
        )
        .await?;
    ombi.endpoint.decode(
        &response,
        "what the curator holds could not be read through Ombi",
    )
}

fn capitalised(word: &str) -> String {
    let mut letters = word.chars();
    letters
        .next()
        .map(|first| first.to_ascii_uppercase().to_string() + letters.as_str())
        .unwrap_or_default()
}

/// A number Ombi writes as text.
fn number(field: Option<&Value>) -> Option<u32> {
    field
        .and_then(Value::as_str)
        .and_then(|text| text.parse().ok())
        .or_else(|| {
            field
                .and_then(Value::as_u64)
                .and_then(|id| u32::try_from(id).ok())
        })
}

fn held_to_an_address(ombi: &Ombi, at: &Endpoint) -> Result<(), Failure> {
    if an_address(&at.host, at.port, &at.base) {
        Ok(())
    } else {
        Err(ombi.refused(NOT_AN_ADDRESS))
    }
}

fn not_in_shape(ombi: &Ombi) -> Failure {
    ombi.refused("the curators Ombi hands requests to are not in the shape expected")
}

const fn kind_named(kind: Kind) -> &'static str {
    match kind {
        Kind::Tv => "series",
        Kind::Movies => "films",
    }
}

#[cfg(test)]
mod tests;
