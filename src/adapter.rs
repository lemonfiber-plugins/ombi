//! What this adapter says it is, and the kit that serves its contract.

use std::sync::Arc;
use std::time::Duration;

use lemonfiber_adapter_kit::{Kit, Readiness};
use lemonfiber_contract::adapter::{About, Release};
use lemonfiber_contract::capabilities::request;
use lemonfiber_contract::{Failure, Refusal, Served};

use crate::ombi::{Ombi, SERVICE};

/// Where Ombi answers, by its service id and the port it listens on.
pub const ADDRESS: &str = "http://ombi:5000";

/// The part of `upstream.json` holding the key Ombi answers its API to.
pub const API_KEY: &str = "api_key";

/// The upstream this adapter fronts, as its project names itself.
pub const UPSTREAM: &str = "Ombi";

/// The most one operation may take before it is answered as Ombi not answering, short of
/// the deadline the contract gives every `request.intake` operation.
pub const ANSWERED_WITHIN: Duration = Duration::from_secs(12);

include!(concat!(env!("OUT_DIR"), "/fronted.rs"));

/// What this adapter says it is: the contract it speaks and the release it supports.
#[must_use]
pub fn about() -> About {
    About {
        speaks: vec![lemonfiber_contract::spoken(
            request::intake::CAPABILITY,
            request::intake::MAJOR,
        )],
        upstream: UPSTREAM.to_owned(),
        releases: vec![Release {
            version: RELEASE.to_owned(),
            digest: DIGEST.to_owned(),
        }],
    }
}

/// The contract, served from `ombi` under `key`, ready while Ombi answers.
#[must_use]
pub fn kit(key: String, ombi: Arc<Ombi>) -> Kit {
    let asked = Arc::clone(&ombi);
    let ready: Readiness = Arc::new(move || {
        let asked = Arc::clone(&asked);
        Box::pin(async move { asked.answers().await })
    });
    Kit::new(key, about())
        .ready_when(ready)
        .serving(bounded(request::intake::served(ombi)))
}

/// `served`, each operation answered within [`ANSWERED_WITHIN`] or refused as Ombi not
/// answering; one refused so runs on to its end.
fn bounded(served: Served) -> Served {
    Served::new(served.capability, served.major, move |operation, body| {
        let served = served.clone();
        Box::pin(async move {
            let running = tokio::spawn(async move { served.dispatch(&operation, body).await });
            match tokio::time::timeout(ANSWERED_WITHIN, running).await {
                Ok(Ok(answered)) => answered,
                _ => Err(Refusal::from(&Failure::Unavailable {
                    service: SERVICE.to_owned(),
                })),
            }
        })
    })
}

#[cfg(test)]
mod tests;
