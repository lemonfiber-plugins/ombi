//! Where Ombi signs the household in: the Jellyfin it holds, the key it holds there, which
//! the adapter mints with the administrator's password once and never keeps, and the
//! owner it imports from Jellyfin as its administrator.

use std::sync::Arc;

use lemonfiber_adapter_kit::endpoint::Endpoint as Reaching;
use lemonfiber_ports::http::{Method, Request, Response, JSON};
use lemonfiber_ports::service::{Credential, Endpoint, Failure, IdentitySource, MediaServerLink};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{members, unsupported, Ombi, CONTENT_TYPE, JELLYFIN, MINTED_AS, NOT_AN_ADDRESS};

const SETTINGS: &str = "/Settings/jellyfin";

const TESTER: &str = "/Tester/jellyfin";

const PLAIN: u16 = 80;

const SECURE: u16 = 443;

const LONGEST_HOST: usize = 253;

const BASE_MARKS: &[u8] = b"-._~/";

const HELD_ELSEWHERE: &str = "Ombi already holds a Jellyfin other than the one lemonfiber \
     names, so its setup is left unfinished";

const NO_MEDIA_SERVER: &str = "Ombi reaches no Jellyfin yet";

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
struct SignedIn {
    #[serde(default)]
    access_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Keys {
    #[serde(default)]
    items: Vec<Key>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct Key {
    #[serde(default)]
    access_token: String,
    #[serde(default)]
    app_name: String,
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

/// Sign the household in through `source`: the Jellyfin and its key where Ombi holds none,
/// and the owner `source`'s credential names imported as Ombi's administrator.
pub(super) async fn configure(ombi: &Ombi, source: &IdentitySource) -> Result<(), Failure> {
    let (username, password) = signing(source)?;
    if !source.members_sign_in {
        return Err(unsupported(OFFERS_SIGN_IN));
    }
    let reached = taken_apart(&source.at).ok_or_else(|| ombi.refused(NOT_AN_ADDRESS))?;
    match held(ombi).await?.servers.first() {
        Some(server) if server.is(&reached) => {}
        Some(_) => return Err(ombi.refused(HELD_ELSEWHERE)),
        None => {
            let jellyfin = Reaching::new(
                Arc::clone(&ombi.http),
                source.at.trim_end_matches('/'),
                JELLYFIN,
            );
            let (key, about) = minted(&jellyfin, username, password).await?;
            let settings = json!({
                "enable": true,
                "servers": [{
                    "name": about.server_name,
                    "serverId": about.id,
                    "ip": reached.host,
                    "port": reached.port,
                    "ssl": reached.secure,
                    "subDir": reached.base,
                    "apiKey": key,
                    "serverHostname": "",
                    "enableEpisodeSearching": false,
                    "jellyfinSelectedLibraries": [],
                }],
            });
            ombi.written(Method::Post, SETTINGS, &settings).await?;
        }
    }
    members::owner(ombi, username).await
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
    let mut settings: Value = ombi
        .read(SETTINGS, "the Jellyfin Ombi holds could not be read")
        .await?;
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
    ombi.read(SETTINGS, "the Jellyfin Ombi holds could not be read")
        .await
}

/// The name and password `source` signs Ombi's owner in with, refused for an identity
/// source or a credential Ombi does not sign in through.
fn signing(source: &IdentitySource) -> Result<(&str, &str), Failure> {
    match (source.protocol.0.as_str(), &source.credential) {
        (JELLYFIN, Some(Credential::UserPass { username, password })) => Ok((username, password)),
        (JELLYFIN, _) => Err(unsupported(
            "it signs a household in through Jellyfin by an administrator's name and password",
        )),
        (other, _) => Err(unsupported(&format!(
            "it signs a household in through Jellyfin alone, not through {other}"
        ))),
    }
}

/// A key Jellyfin makes for Ombi, signed in once as `username` with `password`, and what
/// that Jellyfin says it is. The session the key is made under is ended after.
async fn minted(
    jellyfin: &Reaching,
    username: &str,
    password: &str,
) -> Result<(String, About), Failure> {
    let body = json!({ "Username": username, "Pw": password }).to_string();
    let response = sent(
        jellyfin,
        Method::Post,
        "/Users/AuthenticateByName",
        CLIENT,
        Some(body),
    )
    .await?;
    let signed_in: SignedIn = jellyfin.decode(&response, "Jellyfin's sign-in could not be read")?;
    if signed_in.access_token.is_empty() {
        return Err(jellyfin.unauthorised());
    }
    let session = format!("{CLIENT}, Token=\"{}\"", signed_in.access_token);
    let made = sent(
        jellyfin,
        Method::Post,
        &format!("/Auth/Keys?App={MINTED_AS}"),
        &session,
        None,
    )
    .await?;
    jellyfin.expect_success(&made)?;
    let listed = sent(jellyfin, Method::Get, "/Auth/Keys", &session, None).await?;
    let keys: Keys = jellyfin.decode(&listed, "Jellyfin's keys could not be read")?;
    let key = keys
        .items
        .into_iter()
        .rev()
        .find(|key| key.app_name == MINTED_AS && !key.access_token.is_empty())
        .map(|key| key.access_token)
        .ok_or_else(|| jellyfin.refused("Jellyfin lists no key made for Ombi"))?;
    let told = sent(jellyfin, Method::Get, "/System/Info/Public", CLIENT, None).await?;
    let about: About = jellyfin.decode(&told, "what Jellyfin is could not be read")?;
    let _ended = sent(jellyfin, Method::Post, "/Sessions/Logout", &session, None).await;
    Ok((key, about))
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
