//! What this adapter says it is, and the kit that serves its contract.

use std::sync::Arc;
use std::time::Duration;

use lemonfiber_adapter_kit::{spawned, Kit, Readiness};
use lemonfiber_contract::adapter::{About, Release, Statement};
use lemonfiber_contract::capabilities::request;
use lemonfiber_contract::{Failure, Reasoned, Refusal, Served, Spoken};
use tokio::sync::Mutex;
use tokio::time::Instant;

use crate::ombi::{Ombi, SERVICE, SESSIONS_STAY};

/// Where Ombi answers, by its service id and the port it listens on.
pub const ADDRESS: &str = "http://ombi:5000";

/// The part of `upstream.json` holding the key Ombi answers its API to.
pub const API_KEY: &str = "api_key";

/// The upstream this adapter fronts, as its project names itself.
pub const UPSTREAM: &str = "Ombi";

/// The most one operation may take before it is answered as Ombi not answering, short of
/// the deadline the contract gives every `request.intake` operation.
pub const ANSWERED_WITHIN: Duration = Duration::from_secs(12);

/// Every operation that changes what Ombi holds or what the adapter keeps, each run only
/// once the one before it has ended.
pub const CHANGING: [&str; 19] = [
    "establish",
    "configure_identity",
    "link_members",
    "approval_first",
    "remove_member",
    "tell",
    "add_fulfilment_target",
    "move_fulfilment_target",
    "refile_fulfilment_target",
    "link_media_server",
    "set_asking",
    "set_quota",
    "approves_own",
    "decide",
    "hold_requests",
    "release_requests",
    "set_notices",
    "ask",
    "set_route_out",
];

/// The minor of `request.intake` this adapter answers every operation of.
pub const INTAKE_MINOR: u32 = 4;

include!(concat!(env!("OUT_DIR"), "/fronted.rs"));

/// Each contract this adapter speaks, offering every operation of it but the one that ends sessions.
const SPEAKS: &[Spoken] = &[request::intake::speaking(INTAKE_MINOR).without(&[Reasoned {
    operation: request::intake::end_sessions::OPERATION,
    why: SESSIONS_STAY,
}])];

/// What this adapter states of itself: what it speaks and offers, and the release it supports.
fn statement() -> Statement {
    Statement {
        speaks: SPEAKS,
        upstream: UPSTREAM.to_owned(),
        releases: vec![Release {
            version: RELEASE.to_owned(),
            digest: DIGEST.to_owned(),
        }],
    }
}

/// What this adapter says it is.
#[must_use]
pub fn about() -> About {
    statement().about()
}

/// The contract, served from `ombi` under `key`, ready while Ombi answers.
#[must_use]
pub fn kit(key: String, ombi: Arc<Ombi>) -> Kit {
    let asked = Arc::clone(&ombi);
    let ready: Readiness = Arc::new(move || {
        let asked = Arc::clone(&asked);
        Box::pin(async move { asked.answers().await })
    });
    Kit::new(key, statement())
        .ready_when(ready)
        .serving(bounded(request::intake::served(ombi)))
}

/// `served`, each operation answered within [`ANSWERED_WITHIN`] or refused as Ombi not
/// answering. One of [`CHANGING`] waits for the one before it to end, and is never run
/// where it is refused while it waits; one refused once it runs runs on to its end.
fn bounded(served: Served) -> Served {
    let turn = Arc::new(Mutex::new(()));
    Served::new(served.capability, served.major, move |operation, body| {
        let served = served.clone();
        let turn = Arc::clone(&turn);
        Box::pin(async move {
            let by = Instant::now() + ANSWERED_WITHIN;
            let held = if CHANGING.contains(&operation.as_str()) {
                let Ok(held) = tokio::time::timeout_at(by, turn.lock_owned()).await else {
                    return Err(not_answering());
                };
                Some(held)
            } else {
                None
            };
            let running = spawned(async move {
                let answered = served.dispatch(&operation, body).await;
                drop(held);
                answered
            });
            match tokio::time::timeout_at(by, running).await {
                Ok(Ok(answered)) => answered,
                _ => Err(not_answering()),
            }
        })
    })
}

/// The refusal for Ombi not answering in time.
fn not_answering() -> Refusal {
    Refusal::from(&Failure::Unavailable {
        service: SERVICE.to_owned(),
    })
}

#[cfg(test)]
mod tests;
