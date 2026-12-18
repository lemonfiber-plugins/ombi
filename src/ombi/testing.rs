//! What every test of the client builds on: an Ombi answering from a script, the key it
//! is asked with, and what it was sent.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use lemonfiber_fixtures::http::{Answer, Fake};
use lemonfiber_fixtures::scratch::Scratch;
use lemonfiber_fixtures::support::FixedRandom;
use lemonfiber_ports::http::Method;

use super::Ombi;

pub const BASE: &str = crate::adapter::ADDRESS;

pub const KEY: &str = "0123456789abcdef0123456789abcdef";

pub const MEMBER: &str = "5d2c0a3e-8f1b-4c6d-9e7a-1b2c3d4e5f60";

pub const JELLYFIN_ID: &str = "a7f3a7f3a7f3a7f3a7f3a7f3a7f3a7f3";

/// A directory of its own for each test that asks for one.
pub fn kept() -> Scratch {
    static TAKEN: AtomicUsize = AtomicUsize::new(0);
    Scratch::new(&format!("ombi-{}", TAKEN.fetch_add(1, Ordering::Relaxed)))
}

/// An Ombi at [`BASE`] asked over `http` with [`KEY`], keeping its account in `kept`.
pub fn ombi_in(http: &Arc<Fake>, kept: &Scratch) -> Ombi {
    Ombi::new(
        http.clone(),
        BASE,
        Arc::new(KEY.to_owned()),
        kept.path(),
        Arc::new(FixedRandom(Some(vec![0xab; 32]))),
    )
}

/// An Ombi answering `replies` in turn, and the transport they came through.
pub fn scripted(replies: Vec<(u16, &str)>) -> (Ombi, Arc<Fake>, Scratch) {
    let http = Fake::in_turn(
        replies
            .into_iter()
            .map(|(status, body)| Answer::reply(status, body.to_owned()))
            .collect(),
    );
    let kept = kept();
    (ombi_in(&http, &kept), http, kept)
}

/// Each request `http` was sent: its method, its path beneath [`BASE`] and its body.
pub fn sent(http: &Fake) -> Vec<(Method, String, Option<String>)> {
    http.requests()
        .into_iter()
        .map(|one| {
            (
                one.method,
                one.url.trim_start_matches(BASE).to_owned(),
                one.body,
            )
        })
        .collect()
}

/// The paths of what `http` was sent, in order.
pub fn paths(http: &Fake) -> Vec<String> {
    sent(http).into_iter().map(|(_, path, _)| path).collect()
}

/// The body of the `nth` request `http` was sent, read as JSON.
pub fn body(http: &Fake, nth: usize) -> serde_json::Value {
    sent(http)
        .into_iter()
        .nth(nth)
        .and_then(|(_, _, body)| body)
        .and_then(|body| serde_json::from_str(&body).ok())
        .unwrap_or_default()
}
