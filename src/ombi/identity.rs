//! Where Ombi signs the household in: the Jellyfin it holds, the key it holds there, which
//! lemonfiber hands it and the adapter never keeps, and the owner it imports from Jellyfin
//! as its administrator, by the name `establish` was given.

use std::sync::Arc;

use lemonfiber_adapter_kit::endpoint::Endpoint as Reaching;
use lemonfiber_ports::http::{Method, Request, Response, JSON};
use lemonfiber_ports::service::{Credential, Endpoint, Failure, IdentitySource, MediaServerLink};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{members, owner, unsupported, Ombi, CONTENT_TYPE, JELLYFIN, NOT_AN_ADDRESS};

const SETTINGS: &str = "/Settings/jellyfin";

const TESTER: &str = "/Tester/jellyfin";

const PLAIN: u16 = 80;

const SECURE: u16 = 443;

const LONGEST_HOST: usize = 253;

const BASE_MARKS: &[u8] = b"-._~/";

const HELD_ELSEWHERE: &str = "Ombi already holds a Jellyfin other than the one lemonfiber \
     names, so its setup is left unfinished";

const NO_MEDIA_SERVER: &str = "Ombi reaches no Jellyfin yet";

const UNREAD: &str = "the Jellyfin Ombi holds could not be read";

const UNNAMED: &str = "Ombi was given no owner's name to import from Jellyfin, which \
     lemonfiber names as it first sets Ombi up";

const OFFERS_SIGN_IN: &str = "Ombi's page signs in every member it imported from Jellyfin, \
     and has no switch to stop it";

/// How Jellyfin is told which program asks it, as its own clients say.
const CLIENT: &str = "MediaBrowser Client=\"lemonfiber\", Device=\"Ombi adapter\", \
     DeviceId=\"lemonfiber-ombi-adapter\", Version=\"1\"";

/// Where Ombi reaches Jellyfin, taken apart as Ombi holds it.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Reached {
    pub(super) secure: bool,
    pub(super) host: String,
    pub(super) port: u16,
    pub(super) base: String,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Held {
    #[serde(default)]
    enable: bool,
    #[serde(default)]
    servers: Vec<Server>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Server {
    #[serde(default)]
    ip: String,
    #[serde(default)]
    port: u16,
    #[serde(default)]
    ssl: bool,
    #[serde(default)]
    sub_dir: Option<String>,
    #[serde(default)]
    api_key: String,
}

impl Server {
    fn is(&self, reached: &Reached) -> bool {
        self.ip == reached.host
            && self.port == reached.port
            && self.ssl == reached.secure
            && self.sub_dir.as_deref().unwrap_or("") == reached.base
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct About {
    #[serde(default)]
    id: String,
    #[serde(default)]
    server_name: String,
}

/// Whether Ombi signs the household in through a Jellyfin already.
pub(super) async fn initialized(ombi: &Ombi) -> Result<bool, Failure> {
    let held = held(ombi).await?;
    Ok(held.enable && !held.servers.is_empty())
}

/// Sign the household in through `source`: the Jellyfin it names reached with the key
/// `source` carries, proved by Ombi before it is kept, and the owner `establish` named
/// imported as Ombi's administrator.
pub(super) async fn configure(ombi: &Ombi, source: &IdentitySource) -> Result<(), Failure> {
    let key = keyed(source)?;
    if !source.members_sign_in {
        return Err(unsupported(OFFERS_SIGN_IN));
    }
    let reached = taken_apart(&source.at).ok_or_else(|| ombi.refused(NOT_AN_ADDRESS))?;
    let owner = owner::named(ombi)
        .await?
        .ok_or_else(|| ombi.refused(UNNAMED))?;
    let mut settings: Value = ombi.read(SETTINGS, UNREAD).await?;
    let held: Held = serde_json::from_value(settings.clone()).map_err(|_| {
        ombi.refused(&format!(
            "{UNREAD}: the answer is not in the shape expected"
        ))
    })?;
    let mut server = match held.servers.first() {
        Some(server) if server.is(&reached) => settings
            .get_mut("servers")
            .and_then(Value::as_array_mut)
            .and_then(|servers| servers.first_mut())
            .map(std::mem::take)
            .unwrap_or_default(),
        Some(_) => return Err(ombi.refused(HELD_ELSEWHERE)),
        None => {
            let jellyfin = Reaching::new(
                Arc::clone(&ombi.http),
                source.at.trim_end_matches('/'),
                JELLYFIN,
            );
            let about = about(&jellyfin).await?;
            json!({
                "name": about.server_name,
                "serverId": about.id,
                "ip": reached.host,
                "port": reached.port,
                "ssl": reached.secure,
                "subDir": reached.base,
                "serverHostname": "",
                "enableEpisodeSearching": false,
                "jellyfinSelectedLibraries": [],
            })
        }
    };
    if let Some(fields) = server.as_object_mut() {
        fields.insert("apiKey".to_owned(), Value::String(key.to_owned()));
    }
    let response = ombi
        .send(Method::Post, TESTER, Some(server.to_string()))
        .await?;
    ombi.took(&response)?;
    let written = json!({ "enable": true, "servers": [server] });
    ombi.written(Method::Post, SETTINGS, &written).await?;
    members::owner(ombi, &owner).await
}

/// Where Ombi reaches Jellyfin, and the key it presents there.
pub(super) async fn link(ombi: &Ombi) -> Result<MediaServerLink, Failure> {
    let held = held(ombi).await?;
    let server = held
        .servers
        .first()
        .ok_or_else(|| ombi.refused(NO_MEDIA_SERVER))?;
    Ok(MediaServerLink {
        at: Endpoint {
            host: server.ip.clone(),
            port: server.port,
            base: server.sub_dir.clone().unwrap_or_default(),
        },
        key: server.api_key.clone(),
    })
}

/// Ombi reaching Jellyfin at `at` with `key`, proved against Jellyfin before it is kept.
pub(super) async fn linked(ombi: &Ombi, at: &Endpoint, key: &str) -> Result<(), Failure> {
    if !an_address(&at.host, at.port, &at.base) {
        return Err(ombi.refused(NOT_AN_ADDRESS));
    }
    let mut settings: Value = ombi.read(SETTINGS, UNREAD).await?;
    let Some(server) = settings
        .get_mut("servers")
        .and_then(Value::as_array_mut)
        .and_then(|servers| servers.first_mut())
        .and_then(Value::as_object_mut)
    else {
        return Err(ombi.refused(NO_MEDIA_SERVER));
    };
    server.insert("ip".to_owned(), Value::String(at.host.clone()));
    server.insert("port".to_owned(), Value::from(at.port));
    server.insert("subDir".to_owned(), Value::String(at.base.clone()));
    server.insert("apiKey".to_owned(), Value::String(key.to_owned()));
    let tried = Value::Object(server.clone());
    let response = ombi
        .send(Method::Post, TESTER, Some(tried.to_string()))
        .await?;
    ombi.took(&response)?;
    ombi.written(Method::Post, SETTINGS, &settings).await
}

async fn held(ombi: &Ombi) -> Result<Held, Failure> {
    ombi.read(SETTINGS, UNREAD).await
}

/// The key `source` carries for Ombi to reach Jellyfin with, refused for an identity
/// source or a credential Ombi does not finish its setup through.
fn keyed(source: &IdentitySource) -> Result<&str, Failure> {
    match (source.protocol.0.as_str(), &source.credential) {
        (JELLYFIN, Some(Credential::ApiKey(key))) if !key.is_empty() => Ok(key),
        (JELLYFIN, _) => Err(unsupported(
            "it finishes its setup through Jellyfin with a key, and makes its owner from a \
             Jellyfin administrator's name and password",
        )),
        (other, _) => Err(unsupported(&format!(
            "it signs a household in through Jellyfin alone, not through {other}"
        ))),
    }
}

/// What the Jellyfin `jellyfin` reaches says it is, asked without signing in.
async fn about(jellyfin: &Reaching) -> Result<About, Failure> {
    let told = sent(jellyfin, Method::Get, "/System/Info/Public", CLIENT, None).await?;
    jellyfin.decode(&told, "what Jellyfin is could not be read")
}

async fn sent(
    jellyfin: &Reaching,
    method: Method,
    path: &str,
    authorization: &str,
    body: Option<String>,
) -> Result<Response, Failure> {
    let mut headers = vec![(super::AUTHORIZATION.to_owned(), authorization.to_owned())];
    if body.is_some() {
        headers.push((CONTENT_TYPE.to_owned(), JSON.to_owned()));
    }
    jellyfin
        .send(&Request {
            method,
            url: jellyfin.url(path),
            headers,
            body,
            pinned: None,
            deadline: None,
        })
        .await
}

/// `at` taken apart into what Ombi holds of where it reaches Jellyfin, or nothing where it
/// is not an address Ombi can be told.
pub(super) fn taken_apart(at: &str) -> Option<Reached> {
    let (secure, rest) = if let Some(rest) = at.strip_prefix("https://") {
        (true, rest)
    } else {
        (false, at.strip_prefix("http://")?)
    };
    let (authority, base) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));
    let base = base.trim_end_matches('/');
    let (host, port) = match authority.rsplit_once(':') {
        Some((host, port)) => (host, port.parse().ok()?),
        None => (authority, if secure { SECURE } else { PLAIN }),
    };
    an_address(host, port, base).then(|| Reached {
        secure,
        host: host.to_owned(),
        port,
        base: base.to_owned(),
    })
}

pub(super) fn an_address(host: &str, port: u16, base: &str) -> bool {
    a_host(host) && port != 0 && a_base(base)
}

fn a_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= LONGEST_HOST
        && host
            .split('.')
            .all(|label| !label.is_empty() && !label.starts_with('-') && !label.ends_with('-'))
        && host
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'.')
}

fn a_base(base: &str) -> bool {
    (base.is_empty() || base.starts_with('/'))
        && !base.split('/').any(|segment| segment == "..")
        && base
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || BASE_MARKS.contains(&byte))
}

#[cfg(test)]
mod tests;
