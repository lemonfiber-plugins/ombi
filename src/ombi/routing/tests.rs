use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;

use lemonfiber_ports::service::{Failure, RouteOut, RoutingOut};
use serde_json::{json, Value};

use super::super::testing::{scripted, KEY};
use super::KEPT;

const PROXY: &str = "http://ombi-egress:3128";

fn hosts(named: &[&str]) -> BTreeSet<String> {
    named.iter().map(|host| (*host).to_owned()).collect()
}

fn route(carried: &[&str]) -> RouteOut {
    RouteOut {
        proxy: Some(PROXY.to_owned()),
        carried: hosts(carried),
        direct: hosts(&["requests", "sonarr"]),
    }
}

#[tokio::test]
async fn an_ombi_handed_no_route_yet_reaches_nothing_through_a_proxy() {
    let (ombi, http, _kept) = scripted(Vec::new());

    assert_eq!(ombi.route_out().await.ok(), Some(RouteOut::default()));
    assert!(http.requests().is_empty());
}

#[tokio::test]
async fn the_route_handed_is_kept_and_answered_as_it_was_handed_without_asking_ombi() {
    let (ombi, http, _kept) = scripted(Vec::new());
    let handed = route(&["api.themoviedb.org", "plex.tv"]);

    assert!(ombi.set_route_out(&handed).await.is_ok());

    assert_eq!(ombi.route_out().await.ok(), Some(handed));
    assert!(http.requests().is_empty());
}

#[tokio::test]
async fn a_route_naming_no_proxy_is_kept_carrying_nothing() {
    let (ombi, _http, _kept) = scripted(Vec::new());
    let handed = RouteOut {
        proxy: None,
        carried: hosts(&["api.themoviedb.org"]),
        direct: hosts(&["requests"]),
    };

    assert!(ombi.set_route_out(&handed).await.is_ok());

    assert_eq!(
        ombi.route_out().await.ok(),
        Some(RouteOut {
            proxy: None,
            carried: BTreeSet::new(),
            direct: hosts(&["requests"]),
        })
    );
}

#[tokio::test]
async fn the_kept_file_holds_the_route_alone_readable_by_its_owner_and_never_a_secret() {
    let (ombi, _http, kept) = scripted(Vec::new());

    assert!(ombi
        .set_route_out(&route(&["api.themoviedb.org"]))
        .await
        .is_ok());

    let path = kept.path().join(KEPT);
    let contents = std::fs::read_to_string(&path).unwrap_or_default();
    assert_eq!(
        serde_json::from_str::<Value>(&contents).ok(),
        Some(json!({
            "proxy": PROXY, "carried": ["api.themoviedb.org"], "direct": ["requests", "sonarr"]
        }))
    );
    assert!(!contents.contains(KEY), "{contents}");
    assert!(!contents.contains("password"), "{contents}");
    assert_eq!(
        std::fs::metadata(&path)
            .map(|held| held.permissions().mode() & 0o777)
            .ok(),
        Some(0o600)
    );
}

#[tokio::test]
async fn a_route_ombi_cannot_be_told_is_refused_and_nothing_is_kept() {
    let mut routes: Vec<RouteOut> = [
        "https://ombi-egress:3128",
        "http://ombi-egress",
        "http://ombi-egress:3128/",
        "http://ombi-egress:3128/path",
        "http://ombi-egress:0",
        "http://ombi-egress:03128",
        "socks5://ombi-egress:1080",
        "http://user@ombi-egress:3128",
    ]
    .iter()
    .map(|proxy| RouteOut {
        proxy: Some((*proxy).to_owned()),
        ..route(&["api.themoviedb.org"])
    })
    .collect();
    for host in ["requests,evil.example", "*.example", "", "two words"] {
        routes.push(RouteOut {
            direct: hosts(&[host]),
            ..route(&["api.themoviedb.org"])
        });
        routes.push(route(&[host]));
    }
    for handed in routes {
        let (ombi, http, kept) = scripted(Vec::new());
        assert!(
            matches!(
                ombi.set_route_out(&handed).await,
                Err(Failure::Refused { .. })
            ),
            "{handed:?}"
        );
        assert!(http.requests().is_empty(), "{handed:?}");
        assert!(!kept.path().join(KEPT).exists(), "{handed:?}");
    }
}

#[tokio::test]
async fn a_kept_route_that_cannot_be_read_is_refused_rather_than_guessed_at() {
    for contents in [
        "not json",
        r#"{"proxy":null,"carried":[],"direct":[],"key":"x"}"#,
    ] {
        let (ombi, _http, kept) = scripted(Vec::new());
        assert!(std::fs::write(kept.path().join(KEPT), contents).is_ok());
        assert!(
            matches!(ombi.route_out().await, Err(Failure::Refused { .. })),
            "{contents}"
        );
    }
}

#[tokio::test]
async fn a_route_that_cannot_be_kept_is_refused() {
    let (ombi, http, kept) = scripted(Vec::new());
    assert!(std::fs::create_dir(kept.path().join(KEPT)).is_ok());
    assert!(matches!(
        ombi.set_route_out(&route(&[])).await,
        Err(Failure::Refused { .. })
    ));
    assert!(http.requests().is_empty());
}
