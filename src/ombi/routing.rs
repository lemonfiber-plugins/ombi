//! How Ombi reaches hosts outside the machine. Ombi holds no proxy setting of its own;
//! lemonfiber points it at its egress through the environment it starts with, and the
//! egress refuses each host it is not handed. The one fetch Ombi holds a switch for, its
//! updater's, is on only while the route carries it to the host it asks. The adapter
//! keeps the route it was last handed, and answers from it and from that switch.

use std::collections::BTreeSet;
use std::path::Path;

use async_trait::async_trait;
use lemonfiber_adapter_kit::shared::{Shared, SharedName};
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Failure, RouteOut, RoutingOut};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::identity::{a_host, taken_apart};
use super::{cause, Ombi};

/// The file the adapter keeps the route it was last handed in.
const KEPT: &str = "route-out.json";

/// The mode the kept file is written with: the owner's read and write alone.
const OWNER_ONLY: u32 = 0o600;

/// Where Ombi's settings of its updater are read and written.
const UPDATER: &str = "/Settings/Update";

/// The host Ombi's updater asks which release is the newest.
const RELEASES: &str = "api.github.com";

/// Whether Ombi's updater looks for a release and puts it in its own place.
const UPDATING: &str = "autoUpdateEnabled";

/// Whether Ombi's updater runs whatever [`UPDATING`] says.
const TRYING: &str = "testMode";

/// The scheme a proxy Ombi is handed is reached in.
const PLAIN: &str = "http://";

const UNKEPT: &str = "the route Ombi is handed could not be kept or read";

const NOT_AN_UPDATER: &str = "Ombi's updater is not in the shape expected";

const NOT_A_PROXY: &str = "the proxy is not an address of the form http://<host>:<port>";

const NOT_A_HOST: &str = "a host the route names is not one Ombi can be told";

/// The route the adapter keeps: the proxy, the hosts it carries Ombi to and the hosts
/// Ombi reaches without it, and nothing else.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    proxy: Option<String>,
    carried: BTreeSet<String>,
    direct: BTreeSet<String>,
}

#[async_trait]
impl RoutingOut for Ombi {
    async fn route_out(&self) -> Result<RouteOut, Failure> {
        let Some(mut kept) = kept(self).await? else {
            return Ok(RouteOut::default());
        };
        if updating(&updater(self).await?) {
            kept.carried.insert(RELEASES.to_owned());
        } else {
            kept.carried.remove(RELEASES);
        }
        Ok(RouteOut {
            proxy: kept.proxy,
            carried: kept.carried,
            direct: kept.direct,
        })
    }

    async fn set_route_out(&self, route: &RouteOut) -> Result<(), Failure> {
        if !route
            .direct
            .iter()
            .chain(&route.carried)
            .all(|host| a_host(host))
        {
            return Err(self.refused(NOT_A_HOST));
        }
        if route.proxy.as_deref().is_some_and(|proxy| !a_proxy(proxy)) {
            return Err(self.refused(NOT_A_PROXY));
        }
        let carried = if route.proxy.is_some() {
            route.carried.clone()
        } else {
            BTreeSet::new()
        };
        switched(self, carried.contains(RELEASES)).await?;
        keep(
            self,
            &Kept {
                proxy: route.proxy.clone(),
                carried,
                direct: route.direct.clone(),
            },
        )
        .await
    }
}

/// Ombi's settings of its updater, as it answers them.
async fn updater(ombi: &Ombi) -> Result<Value, Failure> {
    let settings: Value = ombi.read(UPDATER, "Ombi's updater").await?;
    if settings.is_object() {
        Ok(settings)
    } else {
        Err(ombi.refused(NOT_AN_UPDATER))
    }
}

/// Whether the updater `settings` hold looks for a release.
fn updating(settings: &Value) -> bool {
    [UPDATING, TRYING]
        .iter()
        .any(|field| settings.get(field).and_then(Value::as_bool) == Some(true))
}

/// Ombi's updater switched on where `on` and off where not, the rest of its settings as they
/// were, and nothing written where it is so already.
async fn switched(ombi: &Ombi, on: bool) -> Result<(), Failure> {
    let mut settings = updater(ombi).await?;
    if updating(&settings) == on {
        return Ok(());
    }
    if let Some(fields) = settings.as_object_mut() {
        fields.insert(UPDATING.to_owned(), Value::Bool(on));
        fields.insert(TRYING.to_owned(), Value::Bool(false));
    }
    ombi.written(Method::Post, UPDATER, &settings).await
}

/// Whether `proxy` is exactly `http://<host>:<port>`.
fn a_proxy(proxy: &str) -> bool {
    taken_apart(proxy).is_some_and(|reached| {
        !reached.secure
            && reached.base.is_empty()
            && proxy == format!("{PLAIN}{}:{}", reached.host, reached.port)
    })
}

/// The route the adapter kept, or none kept yet.
async fn kept(ombi: &Ombi) -> Result<Option<Kept>, Failure> {
    held(&ombi.kept).await.map_err(|why| unkept(ombi, why))
}

/// `kept` written as the route the adapter keeps, readable by its owner alone.
async fn keep(ombi: &Ombi, kept: &Kept) -> Result<(), Failure> {
    holding(&ombi.kept, kept)
        .await
        .map_err(|why| unkept(ombi, why))
}

/// The route `directory` holds, or none kept yet.
async fn held(directory: &Path) -> Result<Option<Kept>, &'static str> {
    let name = SharedName::new(KEPT).map_err(|why| cause(&why))?;
    let read = Shared::at(directory).read(&name).await;
    let Some(contents) = read.map_err(|why| cause(&why))? else {
        return Ok(None);
    };
    serde_json::from_slice(&contents)
        .map(Some)
        .map_err(|_| "it is not in the shape the adapter writes")
}

/// `kept` written into `directory`, readable by its owner alone.
async fn holding(directory: &Path, kept: &Kept) -> Result<(), &'static str> {
    let name = SharedName::new(KEPT).map_err(|why| cause(&why))?;
    let contents = serde_json::to_vec(kept).unwrap_or_default();
    let written = Shared::at(directory)
        .write(&name, contents, OWNER_ONLY)
        .await;
    written.map_err(|why| cause(&why))
}

/// The refusal for the route kept or read, failing for `why`.
fn unkept(ombi: &Ombi, why: &'static str) -> Failure {
    ombi.refused_in_parts(&[UNKEPT, ": ", why])
}

#[cfg(test)]
mod tests;
