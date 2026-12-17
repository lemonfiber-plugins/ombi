//! How Ombi reaches hosts outside the machine. Ombi holds no proxy setting of its own and
//! no switch for any fetch it makes; lemonfiber points it at its egress through the
//! environment it starts with. The adapter keeps the route it was last handed, which a
//! restart takes up, and answers from it.

use std::collections::BTreeSet;
use std::path::Path;

use async_trait::async_trait;
use lemonfiber_adapter_kit::shared::{Shared, SharedName};
use lemonfiber_ports::service::{Failure, RouteOut, RoutingOut};
use serde::{Deserialize, Serialize};

use super::identity::{a_host, taken_apart};
use super::Ombi;

/// The file the adapter keeps the route it was last handed in.
const KEPT: &str = "route-out.json";

/// The mode the kept file is written with: the owner's read and write alone.
const OWNER_ONLY: u32 = 0o600;

/// The scheme a proxy Ombi is handed is reached in.
const PLAIN: &str = "http://";

const UNKEPT: &str = "the route Ombi is handed could not be kept or read";

const NOT_A_PROXY: &str = "the proxy is not an address of the form http://<host>:<port>";

const NOT_A_HOST: &str = "a host the route names is not one Ombi can be told";

/// The route the adapter keeps: the proxy, the hosts it carries Ombi to and the hosts
/// Ombi reaches without it, and nothing else.
#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Kept {
    proxy: Option<String>,
    carried: BTreeSet<String>,
    direct: BTreeSet<String>,
}

#[async_trait]
impl RoutingOut for Ombi {
    async fn route_out(&self) -> Result<RouteOut, Failure> {
        let kept = kept(self).await?;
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

/// Whether `proxy` is exactly `http://<host>:<port>`.
fn a_proxy(proxy: &str) -> bool {
    taken_apart(proxy).is_some_and(|reached| {
        !reached.secure
            && reached.base.is_empty()
            && proxy == format!("{PLAIN}{}:{}", reached.host, reached.port)
    })
}

/// Why the route kept beside the adapter could not be read or written.
type Unkept = Box<dyn std::error::Error + Send + Sync>;

/// The route the adapter kept, or none kept yet.
async fn kept(ombi: &Ombi) -> Result<Kept, Failure> {
    held(&ombi.kept).await.map_err(|why| unkept(ombi, &why))
}

/// `kept` written as the route the adapter keeps, readable by its owner alone.
async fn keep(ombi: &Ombi, kept: &Kept) -> Result<(), Failure> {
    holding(&ombi.kept, kept)
        .await
        .map_err(|why| unkept(ombi, &why))
}

/// The route `directory` holds, or none kept yet.
async fn held(directory: &Path) -> Result<Kept, Unkept> {
    let name = SharedName::new(KEPT)?;
    let Some(contents) = Shared::at(directory).read(&name).await? else {
        return Ok(Kept::default());
    };
    Ok(serde_json::from_slice(&contents)?)
}

/// `kept` written into `directory`, readable by its owner alone.
async fn holding(directory: &Path, kept: &Kept) -> Result<(), Unkept> {
    let name = SharedName::new(KEPT)?;
    let contents = serde_json::to_vec(kept)?;
    Ok(Shared::at(directory)
        .write(&name, contents, OWNER_ONLY)
        .await?)
}

/// The refusal for the route kept or read, failing for `why`.
fn unkept(ombi: &Ombi, why: &dyn std::fmt::Display) -> Failure {
    ombi.refused(&format!("{UNKEPT}: {why}"))
}

#[cfg(test)]
mod tests;
