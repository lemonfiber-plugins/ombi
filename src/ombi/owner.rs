//! Ombi's first run: the local administrator the adapter makes for itself, kept owner-only
//! in the adapter's configuration directory, the key lemonfiber minted, written into
//! Ombi's own settings with the analytics Ombi collects switched off, and the name of the
//! household's owner, kept beside it for the setup to import from Jellyfin.

use std::fmt::Write as _;

use lemonfiber_adapter_kit::presented;
use lemonfiber_adapter_kit::shared::{Shared, SharedName, Unshared};
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Credential, Failure, IdentitySource, Requests};
use serde::Deserialize;
use serde_json::{json, Value};

use super::{cause, unkeyed, Ombi, ACTING_AS, API, AUTHORIZATION, JELLYFIN, OMBI_SETTINGS};

/// The file the adapter's account on Ombi is kept in.
const ACCOUNT: &str = "owner-account.json";

/// The file the household owner's name is kept in.
const OWNER: &str = "owner-name.json";

/// The mode it is kept with: the adapter's alone.
const KEPT: u32 = 0o600;

/// How many random bytes its password is made from.
const MADE_BYTES: usize = 32;

/// Said where what the adapter keeps of an account is not as it writes it.
const NOT_ITS_SHAPE: &str = "it is not in the shape the adapter writes";

const PASSWORD: &str = "password";

#[derive(Deserialize)]
struct Ran {
    result: bool,
}

#[derive(Deserialize)]
struct Token {
    #[serde(default)]
    access_token: String,
}

#[derive(Deserialize)]
struct Owner {
    #[serde(default)]
    username: String,
}

#[derive(Deserialize)]
struct Account {
    #[serde(default)]
    password: String,
}

/// Make Ombi answer the key lemonfiber minted: keep the name of the owner `source` signs in
/// as, run its first run as the adapter's own administrator where nobody has, and write
/// the key into its settings.
pub(super) async fn establish(ombi: &Ombi, source: &IdentitySource) -> Result<(), Failure> {
    if let (JELLYFIN, Some(Credential::UserPass { username, .. })) =
        (source.protocol.0.as_str(), &source.credential)
    {
        keep_owner(ombi, username).await?;
    }
    match Requests::answers(ombi).await {
        Ok(()) => return Ok(()),
        Err(Failure::Unauthorised { .. }) => {}
        Err(failure) => return Err(failure),
    }
    let key = ombi.key()?;
    let password = account(ombi).await?;
    presented(&password);
    if !ran(ombi).await? {
        sent(
            ombi,
            Method::Post,
            "/Identity/Wizard",
            &json!({
                "username": ACTING_AS,
                "password": password,
                "usePlexAdminAccount": false,
            }),
        )
        .await
        .and_then(|response| ombi.took(&response))?;
    }
    let token = signed_in(ombi, &password).await?;
    keyed(ombi, &token, key).await
}

/// Whether `establish` has yet to be handed who the household's owner is on Jellyfin: their
/// name, which it keeps, and nothing else of theirs, since Ombi is sent no password. A kept
/// name that cannot be made out is due again.
pub(super) async fn due(ombi: &Ombi, source: &IdentitySource) -> Result<bool, Failure> {
    Ok(source.protocol.0 == JELLYFIN
        && !written(ombi)
            .await?
            .is_some_and(|written| matches!(username(&written), Ok(Some(_)))))
}

/// Whether Ombi's first run has been made, which makes its first administrator, as Ombi says
/// without a key.
pub(super) async fn ran(ombi: &Ombi) -> Result<bool, Failure> {
    let request = unkeyed(
        Method::Get,
        ombi.endpoint.url(&format!("{API}/Status/Wizard")),
        None,
    );
    let response = ombi.endpoint.send(&request).await?;
    let ran: Ran = ombi
        .endpoint
        .decode(&response, "whether Ombi ran its first run")?;
    Ok(ran.result)
}

/// A session for the adapter's administrator.
async fn signed_in(ombi: &Ombi, password: &str) -> Result<String, Failure> {
    let response = sent(
        ombi,
        Method::Post,
        "/Token",
        &json!({
            "username": ACTING_AS,
            "password": password,
            "rememberMe": false,
            "usePlexOAuth": false,
        }),
    )
    .await?;
    let token: Token = ombi.endpoint.decode(&response, "Ombi's session")?;
    if token.access_token.is_empty() {
        return Err(ombi.endpoint.unauthorised());
    }
    Ok(token.access_token)
}

/// `key` written into Ombi's settings with the session `token`, its analytics switched
/// off beside it.
async fn keyed(ombi: &Ombi, token: &str, key: String) -> Result<(), Failure> {
    let url = ombi.endpoint.url(&format!("{API}{OMBI_SETTINGS}"));
    let bearer = (AUTHORIZATION.to_owned(), format!("Bearer {token}"));
    let mut reading = unkeyed(Method::Get, url.clone(), None);
    reading.headers.push(bearer.clone());
    let response = ombi.endpoint.send(&reading).await?;
    let mut settings: Value = ombi.endpoint.decode(&response, "Ombi's settings")?;
    let Some(fields) = settings.as_object_mut() else {
        return Err(ombi.refused("Ombi's settings are not in the shape expected"));
    };
    fields.insert("apiKey".to_owned(), Value::String(key));
    fields.insert("collectAnalyticData".to_owned(), Value::Bool(false));
    let mut writing = unkeyed(Method::Post, url, Some(settings.to_string()));
    writing.headers.push(bearer);
    let written = ombi.endpoint.send(&writing).await?;
    ombi.took(&written)
}

/// `body` sent to `path` with no key, as Ombi is asked before it holds one.
async fn sent(
    ombi: &Ombi,
    method: Method,
    path: &str,
    body: &Value,
) -> Result<lemonfiber_ports::http::Response, Failure> {
    let request = unkeyed(
        method,
        ombi.endpoint.url(&format!("{API}{path}")),
        Some(body.to_string()),
    );
    ombi.endpoint.send(&request).await
}

/// The password of the adapter's administrator, kept in the adapter's configuration
/// directory, made now where none is kept.
async fn account(ombi: &Ombi) -> Result<String, Failure> {
    let kept = Shared::at(&ombi.kept);
    let (name, written) = async {
        let name = SharedName::new(ACCOUNT)?;
        let written = kept.read(&name).await?;
        Ok::<_, Unshared>((name, written))
    }
    .await
    .map_err(|why| unkept(ombi, "read", cause(&why)))?;
    if let Some(written) = written {
        let account: Account = serde_json::from_slice(&written)
            .map_err(|_| unkept(ombi, "read as the adapter wrote it", NOT_ITS_SHAPE))?;
        if account.password.is_empty() {
            return Err(unkept(
                ombi,
                "read as the adapter wrote it",
                "it holds no password",
            ));
        }
        return Ok(account.password);
    }
    let Some(bytes) = ombi
        .random
        .bytes(MADE_BYTES)
        .filter(|bytes| bytes.len() == MADE_BYTES)
    else {
        return Err(unkept(ombi, "made", "the system gave no randomness"));
    };
    let password = bytes.iter().fold(String::new(), |mut password, byte| {
        let _ = write!(password, "{byte:02x}");
        password
    });
    let written = json!({ "username": ACTING_AS, PASSWORD: password }).to_string();
    kept.write(&name, written.into_bytes(), KEPT)
        .await
        .map_err(|why| unkept(ombi, "kept", cause(&why)))?;
    Ok(password)
}

/// The name of the household's owner `establish` kept, or none where it kept none.
pub(super) async fn named(ombi: &Ombi) -> Result<Option<String>, Failure> {
    match written(ombi).await? {
        Some(written) => username(&written)
            .map_err(|_| unnamed(ombi, "read as the adapter wrote it", NOT_ITS_SHAPE)),
        None => Ok(None),
    }
}

/// What the adapter wrote the household owner's name in, or none where it has not.
async fn written(ombi: &Ombi) -> Result<Option<Vec<u8>>, Failure> {
    async {
        let name = SharedName::new(OWNER)?;
        Shared::at(&ombi.kept).read(&name).await
    }
    .await
    .map_err(|why| unnamed(ombi, "read", cause(&why)))
}

/// The name `written` holds, or none where it is empty.
fn username(written: &[u8]) -> Result<Option<String>, serde_json::Error> {
    let owner: Owner = serde_json::from_slice(written)?;
    Ok(Some(owner.username).filter(|username| !username.is_empty()))
}

/// `username` kept as the household owner's name.
async fn keep_owner(ombi: &Ombi, username: &str) -> Result<(), Failure> {
    let written = json!({ "username": username }).to_string();
    async {
        let name = SharedName::new(OWNER)?;
        Shared::at(&ombi.kept)
            .write(&name, written.into_bytes(), KEPT)
            .await
    }
    .await
    .map_err(|why| unnamed(ombi, "kept", cause(&why)))
}

/// The household owner's name, which could not be `done` for `why`.
fn unnamed(ombi: &Ombi, done: &'static str, why: &'static str) -> Failure {
    ombi.refused_in_parts(&["the owner's name could not be ", done, ": ", why])
}

/// The adapter's own account on Ombi, which could not be `done` for `why`.
fn unkept(ombi: &Ombi, done: &'static str, why: &'static str) -> Failure {
    ombi.refused_in_parts(&["its own account on Ombi could not be ", done, ": ", why])
}

#[cfg(test)]
mod tests;
