use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;

use lemonfiber_ports::service::{Failure, RouteOut, RoutingOut};
use serde_json::{json, Value};

use super::super::testing::{body, paths, scripted, KEY};
use super::KEPT;

const PROXY: &str = "http://ombi-egress:3128";

/// Where Ombi's updater is read and written, beneath its address.
const UPDATER: &str = "/api/v1/Settings/Update";

/// Ombi's updater as it answers it, looking for releases where `on`.
fn updater(on: bool) -> String {
    json!({"id": 7, "autoUpdateEnabled": on, "testMode": false, "useScript": true}).to_string()
}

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
async fn the_route_handed_is_kept_and_answered_as_it_was_handed_writing_nothing_into_ombi() {
    let off = updater(false);
    let (ombi, http, _kept) = scripted(vec![(200, &off), (200, &off)]);
    let handed = route(&["api.themoviedb.org", "plex.tv"]);

    assert!(ombi.set_route_out(&handed).await.is_ok());

    assert_eq!(ombi.route_out().await.ok(), Some(handed));
    assert_eq!(paths(&http), [UPDATER, UPDATER]);
}

/// The updater is off wherever the route does not carry Ombi to the host it asks, whether by
/// its own switch or by the one that tries it out, and its other settings stay.
#[tokio::test]
async fn an_updater_the_route_does_not_carry_is_switched_off() {
    let trying = json!({"id": 7, "autoUpdateEnabled": false, "testMode": true, "useScript": true});
    for on in [updater(true), trying.to_string()] {
        for handed in [route(&["api.themoviedb.org"]), RouteOut::default()] {
            let (ombi, http, _kept) = scripted(vec![(200, &on), (200, "true")]);

            assert!(ombi.set_route_out(&handed).await.is_ok());

            assert_eq!(paths(&http), [UPDATER, UPDATER]);
            assert_eq!(
                body(&http, 1),
                json!({
                    "id": 7, "autoUpdateEnabled": false, "testMode": false, "useScript": true
                })
            );
        }
    }
}

#[tokio::test]
async fn an_updater_the_route_carries_is_switched_on() {
    let off = updater(false);
    let (ombi, http, _kept) = scripted(vec![(200, &off), (200, "true")]);

    assert!(ombi
        .set_route_out(&route(&["api.github.com"]))
        .await
        .is_ok());

    assert_eq!(body(&http, 1).get("autoUpdateEnabled"), Some(&json!(true)));
}

/// An updater switched on in Ombi since is answered as a host the route carries it to, so the
/// route handed again switches it off, and one switched off as a host it does not.
#[tokio::test]
async fn an_updater_switched_in_ombi_since_is_answered_as_it_stands() {
    let (on, off) = (updater(true), updater(false));
    let (ombi, _http, _kept) = scripted(vec![(200, &off), (200, &on)]);
    assert!(ombi
        .set_route_out(&route(&["api.themoviedb.org"]))
        .await
        .is_ok());
    assert_eq!(
        ombi.route_out().await.ok(),
        Some(route(&["api.github.com", "api.themoviedb.org"]))
    );

    let (ombi, _http, _kept) = scripted(vec![(200, &on), (200, &off)]);
    assert!(ombi
        .set_route_out(&route(&["api.github.com"]))
        .await
        .is_ok());
    assert_eq!(ombi.route_out().await.ok(), Some(route(&[])));
}

/// An updater that could not be read, is not in the shape expected or was not taken refuses
/// the route, and nothing is kept.
#[tokio::test]
async fn a_route_whose_switch_ombi_does_not_take_is_refused_and_not_kept() {
    let on = updater(true);
    for replies in [
        vec![(500, "")],
        vec![(200, "[]")],
        vec![(200, on.as_str()), (200, "false")],
    ] {
        let (ombi, _http, kept) = scripted(replies);

        assert!(ombi.set_route_out(&route(&[])).await.is_err());
        assert!(!kept.path().join(KEPT).exists());
    }
}

#[tokio::test]
async fn a_route_naming_no_proxy_is_kept_carrying_nothing() {
    let off = updater(false);
    let (ombi, _http, _kept) = scripted(vec![(200, &off), (200, &off)]);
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
    let off = updater(false);
    let (ombi, _http, kept) = scripted(vec![(200, &off)]);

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
    let off = updater(false);
    let (ombi, _http, kept) = scripted(vec![(200, &off)]);
    assert!(std::fs::create_dir(kept.path().join(KEPT)).is_ok());
    assert!(matches!(
        ombi.set_route_out(&route(&[])).await,
        Err(Failure::Refused { .. })
    ));
}
