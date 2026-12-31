//! Ombi, the request service, asked through its own API with the key lemonfiber minted for
//! it, as the local administrator the adapter made for itself.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use lemonfiber_adapter_kit::credential::Holding;
use lemonfiber_adapter_kit::endpoint::Endpoint;
use lemonfiber_adapter_kit::guarding::{own, Part};
use lemonfiber_adapter_kit::shared::Unshared;
use lemonfiber_ports::http::{Http, Method, Request, Response, JSON};
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::random::Random;
use lemonfiber_ports::service::{
    Arrivals, Failure, FulfilmentTarget, HouseholdRequest, IdentitySource, MediaServerLink,
    RegisteredTarget, Requesting, Requests, TargetFiling, Telling,
};
use serde_json::Value;

mod addressing;
mod asking;
mod identity;
mod members;
mod notices;
mod owner;
mod records;
mod routing;
mod searching;
mod targets;
mod telling;
#[cfg(test)]
pub(crate) mod testing;

/// What every failure is blamed on.
pub const SERVICE: &str = "ombi";

/// The identity source Ombi signs a household in through, as the stack names its API.
pub const JELLYFIN: &str = "jellyfin";

/// The administrator the adapter makes for itself on Ombi's first run, and acts as.
pub const ACTING_AS: &str = "lemonfiber";

/// The name the Jellyfin key the adapter mints for Ombi is filed under.
pub const MINTED_AS: &str = "Ombi";

/// Why Ombi is asked to end no session.
pub const SESSIONS_STAY: &str =
    "this adapter ends no session at Ombi, so everybody stays signed in there";

const API: &str = "/api/v1";

const KEY_HEADER: &str = "ApiKey";

const USER_HEADER: &str = "UserName";

const CONTENT_TYPE: &str = "Content-Type";

const AUTHORIZATION: &str = "Authorization";

const STATUS: &str = "/Status";

const USER_MANAGEMENT: &str = "/Settings/UserManagement";

/// Where Ombi's own settings are read and written: its key among them.
const OMBI_SETTINGS: &str = "/Settings/ombi";

const NOT_AN_ADDRESS: &str =
    "that is not an address Ombi can be told: a host, a port and a plain path";

/// The one offset a television request's number is filed under, apart from a film's:
/// Ombi numbers its film requests and its season requests each from one.
pub const TELEVISION: i64 = 1 << 32;

/// A client for one Ombi, presenting the key `held` supplies on every call.
pub struct Ombi {
    endpoint: Endpoint,
    held: Arc<dyn Holding>,
    kept: PathBuf,
    random: Arc<dyn Random>,
}

impl Ombi {
    /// The Ombi reached at `base` over `http`, asked with the key `held` supplies, keeping
    /// the account the adapter makes for itself in `kept` from `random`.
    #[must_use]
    pub fn new(
        http: Arc<dyn Http>,
        base: impl Into<String>,
        held: Arc<dyn Holding>,
        kept: &Path,
        random: Arc<dyn Random>,
    ) -> Self {
        Self {
            endpoint: Endpoint::new(http, base, SERVICE),
            held,
            kept: kept.to_path_buf(),
            random,
        }
    }

    /// Whether Ombi answers its status, which it serves without a key.
    pub async fn answers(&self) -> bool {
        self.endpoint
            .send(&unkeyed(
                Method::Get,
                self.endpoint.url(&format!("{API}{STATUS}")),
                None,
            ))
            .await
            .is_ok_and(|response| response.is_success())
    }

    /// The key lemonfiber minted for Ombi, refused where this adapter holds none.
    fn key(&self) -> Result<String, Failure> {
        self.held
            .key()
            .map_err(|_| self.refused("this adapter holds no key for Ombi"))
    }

    fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<Request, Failure> {
        let key = self.key()?;
        let mut request = unkeyed(method, self.endpoint.url(&format!("{API}{path}")), body);
        request.headers.push((KEY_HEADER.to_owned(), key));
        request
            .headers
            .push((USER_HEADER.to_owned(), ACTING_AS.to_owned()));
        Ok(request)
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<Response, Failure> {
        self.endpoint.send(&self.request(method, path, body)?).await
    }

    async fn send_v2(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
    ) -> Result<Response, Failure> {
        let mut request = self.request(method, path, body)?;
        request.url = self.endpoint.url(&format!("/api/v2{path}"));
        self.endpoint.send(&request).await
    }

    /// `path` read as JSON, a body that does not parse named by `what`.
    async fn read<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        what: &str,
    ) -> Result<T, Failure> {
        let response = self.send(Method::Get, path, None).await?;
        self.endpoint.decode(&response, what)
    }

    /// `body` written to `path` with `method`, and Ombi's answer held to say it took it.
    async fn written(&self, method: Method, path: &str, body: &Value) -> Result<(), Failure> {
        let response = self.send(method, path, Some(body.to_string())).await?;
        self.took(&response)
    }

    /// Nothing where Ombi answered that it took what it was sent: a success whose body is
    /// not `false`, and where it is one of Ombi's results, one saying it succeeded.
    fn took(&self, response: &Response) -> Result<(), Failure> {
        self.endpoint.expect_success(response)?;
        let said: Value = serde_json::from_str(&response.body).unwrap_or(Value::Null);
        if said == Value::Bool(false) {
            return Err(self.refused("Ombi did not take what it was sent"));
        }
        let result = said
            .get("result")
            .or_else(|| said.get("successful"))
            .and_then(Value::as_bool);
        if result == Some(false) {
            return Err(self.endpoint.refused(&said_why(&said)));
        }
        Ok(())
    }

    /// A refusal for `detail`, in the adapter's own words.
    fn refused(&self, detail: &'static str) -> Failure {
        self.endpoint.refused_itself(detail)
    }

    /// A refusal of `what`, since `file` of the adapter's own could not be written or read for
    /// `why`.
    fn unshared(&self, what: &'static str, file: &'static str, why: &Unshared) -> Failure {
        let parts = [Part::Own(what), Part::Own(": "), Part::Unshared(file, why)];
        self.endpoint.refused_saying(&parts)
    }

    /// A refusal of `what`, since `file` of the adapter's own is not in the shape it writes.
    fn misshapen(&self, what: &'static str, file: &'static str) -> Failure {
        self.refused_in_parts(&[what, ": ", file, " is not in the shape the adapter writes"])
    }

    /// A refusal for the sentence `parts` make together, each the adapter's own.
    fn refused_in_parts(&self, parts: &[&'static str]) -> Failure {
        self.endpoint.refused_in_parts(parts)
    }
}

/// A request to `url` presenting nothing.
fn unkeyed(method: Method, url: String, body: Option<String>) -> Request {
    let headers = if body.is_some() {
        vec![(CONTENT_TYPE.to_owned(), JSON.to_owned())]
    } else {
        Vec::new()
    };
    Request {
        method,
        url,
        headers,
        body,
        pinned: None,
        deadline: None,
    }
}

/// What Ombi said of a refusal in one of its results, in its own words where it gave any.
fn said_why(said: &Value) -> String {
    let words: Vec<&str> = ["errorMessage", "message"]
        .into_iter()
        .filter_map(|field| said.get(field).and_then(Value::as_str))
        .chain(
            said.get("errors")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str),
        )
        .filter(|word| !word.is_empty())
        .collect();
    if words.is_empty() {
        "Ombi refused it without saying why".to_owned()
    } else {
        words.join("; ")
    }
}

/// Something Ombi is not asked to do, for `detail`.
pub(super) fn unsupported(detail: &'static str) -> Failure {
    Failure::Unsupported {
        service: SERVICE.to_owned(),
        detail: own(detail),
        behind: None,
    }
}

/// The settings Ombi keeps the one curator of `kind` under.
const fn curator(kind: Kind) -> &'static str {
    match kind {
        Kind::Tv => "sonarr",
        Kind::Movies => "radarr",
    }
}

#[async_trait]
impl Requests for Ombi {
    async fn establish(&self, source: &IdentitySource) -> Result<(), Failure> {
        owner::establish(self, source).await
    }

    async fn owned(&self) -> Result<bool, Failure> {
        owner::ran(self).await
    }

    async fn owner_due(&self, source: &IdentitySource) -> Result<bool, Failure> {
        owner::due(self, source).await
    }

    async fn initialized(&self) -> Result<bool, Failure> {
        identity::initialized(self).await
    }

    async fn configure_identity(&self, source: &IdentitySource) -> Result<(), Failure> {
        identity::configure(self, source).await
    }

    async fn answers(&self) -> Result<(), Failure> {
        let response = self.send(Method::Get, USER_MANAGEMENT, None).await?;
        self.endpoint.expect_success(&response)
    }

    async fn requests(&self) -> Result<Vec<HouseholdRequest>, Failure> {
        records::requests(self).await
    }

    async fn link_members(&self, members: &[String]) -> Result<(), Failure> {
        members::link(self, members).await
    }

    async fn member_for(&self, media_server_id: &str) -> Result<Option<String>, Failure> {
        Ok(members::member(self, media_server_id)
            .await?
            .map(|member| member.id))
    }

    async fn requesting(&self, media_server_id: &str) -> Result<Option<Requesting>, Failure> {
        Ok(members::member(self, media_server_id)
            .await?
            .map(|member| Requesting {
                approves_own: member.approves_own(),
                id: member.id,
            }))
    }

    async fn approval_first(&self, id: &str) -> Result<(), Failure> {
        lemonfiber_ports::service::Approving::approves_own(self, id, false).await
    }

    async fn remove_member(&self, id: &str) -> Result<(), Failure> {
        members::remove(self, id).await
    }

    async fn telling(&self) -> Result<Telling, Failure> {
        telling::telling(self).await
    }

    async fn tell(&self, telling: &Telling) -> Result<(), Failure> {
        telling::tell(self, telling).await
    }

    async fn fulfilment_targets(&self) -> Result<Vec<RegisteredTarget>, Failure> {
        targets::listed(self).await
    }

    async fn add_fulfilment_target(&self, target: &FulfilmentTarget) -> Result<(), Failure> {
        targets::add(self, target).await
    }

    async fn move_fulfilment_target(
        &self,
        held: &RegisteredTarget,
        at: &lemonfiber_ports::service::Endpoint,
        key: &str,
    ) -> Result<(), Failure> {
        targets::moved(self, held, at, key).await
    }

    async fn fulfilment_target_filing(
        &self,
        held: &RegisteredTarget,
    ) -> Result<TargetFiling, Failure> {
        targets::filing(self, held).await
    }

    async fn refile_fulfilment_target(
        &self,
        held: &RegisteredTarget,
        filing: &TargetFiling,
    ) -> Result<(), Failure> {
        targets::refiled(self, held, filing).await
    }

    async fn test_fulfilment_target(
        &self,
        kind: Kind,
        at: &lemonfiber_ports::service::Endpoint,
        key: &str,
    ) -> Result<(), Failure> {
        targets::tested(self, kind, at, key).await
    }

    async fn media_server_link(&self) -> Result<MediaServerLink, Failure> {
        identity::link(self).await
    }

    async fn link_media_server(
        &self,
        at: &lemonfiber_ports::service::Endpoint,
        key: &str,
    ) -> Result<(), Failure> {
        identity::linked(self, at, key).await
    }

    async fn minted_as(&self) -> Result<String, Failure> {
        Ok(MINTED_AS.to_owned())
    }

    async fn end_sessions(&self) -> Result<(), Failure> {
        Err(Failure::withheld())
    }

    /// Nothing is switched on: Ombi goes through every library of films and series Jellyfin
    /// holds, every hour, where none is chosen in it, and lemonfiber chooses none.
    async fn follow_arrivals(
        &self,
        _ours: &[RegisteredTarget],
        _heard: &[String],
    ) -> Result<Arrivals, Failure> {
        Ok(Arrivals::default())
    }
}

#[cfg(test)]
mod tests;
