use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{
    Credential, Endpoint, Failure, IdentitySource, Protocol, Requests,
};
use serde_json::json;

use super::super::testing::{body, paths, scripted, sent, JELLYFIN_ID, MEMBER};
use super::{taken_apart, Reached};

const OTHER: &str = "b8e4b8e4b8e4b8e4b8e4b8e4b8e4b8e4";

fn source(at: &str) -> IdentitySource {
    IdentitySource {
        at: at.to_owned(),
        protocol: Protocol("jellyfin".to_owned()),
        credential: Some(Credential::UserPass {
            username: "owner".to_owned(),
            password: "a-password".to_owned(),
        }),
        members_sign_in: true,
    }
}

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. } | Failure::Unsupported { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

fn held_at(ip: &str, port: u16) -> String {
    json!({
        "enable": true,
        "servers": [{"ip": ip, "port": port, "ssl": false, "subDir": null, "apiKey": "held-key", "name": "Home"}],
    })
    .to_string()
}

fn owner_imported(admin: bool) -> Vec<(u16, String)> {
    let accounts = json!([
        {"id": JELLYFIN_ID, "username": "Owner"},
        {"id": OTHER, "username": "someone"},
    ])
    .to_string();
    let users = json!([
        {"id": MEMBER, "userName": "Owner", "userType": 5,
         "claims": [{"value": "Admin", "enabled": admin}, {"value": "RequestTv", "enabled": true}]},
    ])
    .to_string();
    let mut replies = vec![
        (200, accounts),
        (
            200,
            json!({"importJellyfinUsers": false, "bannedJellyfinUserIds": []}).to_string(),
        ),
        (200, "true".to_owned()),
        (200, String::new()),
        (200, users.clone()),
        (200, "true".to_owned()),
    ];
    if !admin {
        replies.push((200, users));
        replies.push((200, json!({"successful": true}).to_string()));
    }
    replies
}

fn owned(replies: &[(u16, String)]) -> Vec<(u16, &str)> {
    replies
        .iter()
        .map(|(status, text)| (*status, text.as_str()))
        .collect()
}

#[tokio::test]
async fn ombi_set_up_is_one_holding_a_jellyfin_it_signs_in_through() {
    let held = held_at("jellyfin", 8096);
    let (ombi, http, _kept) = scripted(vec![
        (200, held.as_str()),
        (200, r#"{"enable":false,"servers":[]}"#),
    ]);
    assert_eq!(Requests::initialized(&ombi).await.ok(), Some(true));
    assert_eq!(Requests::initialized(&ombi).await.ok(), Some(false));
    assert_eq!(
        paths(&http),
        ["/api/v1/Settings/jellyfin", "/api/v1/Settings/jellyfin"]
    );
}

#[tokio::test(start_paused = true)]
async fn a_fresh_ombi_gets_a_key_minted_at_jellyfin_and_imports_the_owner_as_its_administrator() {
    let mut replies: Vec<(u16, String)> = vec![
        (200, r#"{"enable":false,"servers":[]}"#.to_owned()),
        (200, r#"{"AccessToken":"session","User":{"Id":"x"}}"#.to_owned()),
        (204, String::new()),
        (200, r#"{"Items":[{"AccessToken":"older","AppName":"Other"},{"AccessToken":"minted","AppName":"Ombi"}]}"#.to_owned()),
        (200, r#"{"ServerName":"Home","Id":"server-id"}"#.to_owned()),
        (204, String::new()),
        (200, "true".to_owned()),
    ];
    replies.extend(owner_imported(false));
    let (ombi, http, _kept) = scripted(owned(&replies));
    let outcome = Requests::configure_identity(&ombi, &source("http://jellyfin:8096")).await;
    assert!(outcome.is_ok(), "{outcome:?}");
    let asked: Vec<(Method, String)> = sent(&http)
        .into_iter()
        .map(|(method, path, _)| (method, path))
        .collect();
    assert_eq!(
        asked,
        [
            (Method::Get, "/api/v1/Settings/jellyfin"),
            (
                Method::Post,
                "http://jellyfin:8096/Users/AuthenticateByName"
            ),
            (Method::Post, "http://jellyfin:8096/Auth/Keys?App=Ombi"),
            (Method::Get, "http://jellyfin:8096/Auth/Keys"),
            (Method::Get, "http://jellyfin:8096/System/Info/Public"),
            (Method::Post, "http://jellyfin:8096/Sessions/Logout"),
            (Method::Post, "/api/v1/Settings/jellyfin"),
            (Method::Get, "/api/v1/Jellyfin/users"),
            (Method::Get, "/api/v1/Settings/UserManagement"),
            (Method::Post, "/api/v1/Settings/UserManagement"),
            (Method::Post, "/api/v1/Job/jellyfinuserimporter"),
            (Method::Get, "/api/v1/Identity/Users"),
            (Method::Post, "/api/v1/Settings/UserManagement"),
            (Method::Get, "/api/v1/Identity/Users"),
            (Method::Put, "/api/v1/Identity"),
        ]
        .map(|(method, path)| (method, path.to_owned()))
    );
    assert_eq!(
        body(&http, 1),
        json!({"Username": "owner", "Pw": "a-password"})
    );
    let session = http.requests().get(2).is_some_and(|one| {
        one.headers
            .iter()
            .any(|(name, value)| name == "Authorization" && value.ends_with(", Token=\"session\""))
    });
    assert!(session);
    assert_eq!(
        body(&http, 6),
        json!({"enable": true, "servers": [{
            "name": "Home", "serverId": "server-id", "ip": "jellyfin", "port": 8096,
            "ssl": false, "subDir": "", "apiKey": "minted", "serverHostname": "",
            "enableEpisodeSearching": false, "jellyfinSelectedLibraries": [],
        }]})
    );
    assert_eq!(
        body(&http, 9),
        json!({"importJellyfinUsers": true, "bannedJellyfinUserIds": [OTHER]})
    );
    let roles = body(&http, 14);
    assert_eq!(
        roles.get("claims"),
        Some(
            &json!([{"value": "Admin", "enabled": true}, {"value": "RequestTv", "enabled": true}])
        )
    );
}

#[tokio::test(start_paused = true)]
async fn a_jellyfin_held_already_at_the_same_address_is_kept_and_an_owner_already_administrator_is_left(
) {
    let mut replies = vec![(200, held_at("jellyfin", 8096))];
    replies.extend(owner_imported(true));
    let (ombi, http, _kept) = scripted(owned(&replies));
    let outcome = Requests::configure_identity(&ombi, &source("http://jellyfin:8096/")).await;
    assert!(outcome.is_ok(), "{outcome:?}");
    assert!(!paths(&http)
        .iter()
        .any(|path| path.contains("jellyfin:8096")));
    assert!(!paths(&http).contains(&"/api/v1/Identity".to_owned()));
}

#[tokio::test]
async fn a_jellyfin_held_elsewhere_is_left_and_the_setup_refused() {
    let held = held_at("media", 8096);
    let (ombi, http, _kept) = scripted(vec![(200, held.as_str())]);
    let refused =
        refusal(Requests::configure_identity(&ombi, &source("http://jellyfin:8096")).await);
    assert!(
        refused.starts_with("Ombi already holds a Jellyfin other than"),
        "{refused}"
    );
    assert_eq!(http.requests().len(), 1);
}

#[tokio::test]
async fn only_a_jellyfin_signed_into_by_name_and_password_and_letting_members_in_is_set_up() {
    let (ombi, http, _kept) = scripted(Vec::new());
    let mut plex = source("http://plex:32400");
    plex.protocol = Protocol("plex".to_owned());
    let mut keyed = source("http://jellyfin:8096");
    keyed.credential = Some(Credential::ApiKey("a-key".to_owned()));
    let mut closed = source("http://jellyfin:8096");
    closed.members_sign_in = false;
    let mut said = Vec::new();
    for asked in [plex, keyed, closed] {
        said.push(refusal(Requests::configure_identity(&ombi, &asked).await));
    }
    assert_eq!(
        said,
        [
            "it signs a household in through Jellyfin alone, not through plex",
            "it signs a household in through Jellyfin by an administrator's name and password",
            "Ombi's page signs in every member it imported from Jellyfin, and has no switch to stop it",
        ]
    );
    assert!(http.requests().is_empty());
}

#[tokio::test]
async fn an_address_ombi_cannot_be_told_is_refused_before_anything_is_asked() {
    let (ombi, http, _kept) = scripted(Vec::new());
    let refused = refusal(Requests::configure_identity(&ombi, &source("ftp://jellyfin")).await);
    assert!(
        refused.starts_with("that is not an address Ombi can be told"),
        "{refused}"
    );
    assert!(http.requests().is_empty());
}

#[tokio::test]
async fn a_jellyfin_that_will_not_sign_in_or_lists_no_key_for_ombi_is_refused() {
    let (ombi, _http, _kept) = scripted(vec![
        (200, r#"{"enable":false,"servers":[]}"#),
        (200, r#"{"AccessToken":""}"#),
    ]);
    assert!(matches!(
        Requests::configure_identity(&ombi, &source("http://jellyfin:8096")).await,
        Err(Failure::Unauthorised { .. })
    ));
    let (ombi, _http, _kept) = scripted(vec![
        (200, r#"{"enable":false,"servers":[]}"#),
        (200, r#"{"AccessToken":"session"}"#),
        (204, ""),
        (200, r#"{"Items":[{"AccessToken":"","AppName":"Ombi"}]}"#),
    ]);
    assert_eq!(
        refusal(Requests::configure_identity(&ombi, &source("http://jellyfin:8096")).await),
        "Jellyfin lists no key made for Ombi"
    );
}

#[tokio::test]
async fn the_jellyfin_ombi_reaches_is_answered_and_moved_once_ombi_has_proved_it() {
    let held = held_at("jellyfin", 8096);
    let (ombi, http, _kept) = scripted(vec![
        (200, held.as_str()),
        (200, held.as_str()),
        (200, "true"),
        (200, "true"),
    ]);
    let link = Requests::media_server_link(&ombi).await;
    assert!(link.as_ref().is_ok_and(|link| link.key == "held-key"
        && link.at
            == Endpoint {
                host: "jellyfin".to_owned(),
                port: 8096,
                base: String::new(),
            }));
    let at = Endpoint {
        host: "media".to_owned(),
        port: 8920,
        base: "/jellyfin".to_owned(),
    };
    assert!(Requests::link_media_server(&ombi, &at, "new-key")
        .await
        .is_ok());
    let moved = json!({"ip": "media", "port": 8920, "ssl": false, "subDir": "/jellyfin", "apiKey": "new-key", "name": "Home"});
    assert_eq!(body(&http, 2), moved);
    assert_eq!(body(&http, 3), json!({"enable": true, "servers": [moved]}));
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Settings/jellyfin",
            "/api/v1/Settings/jellyfin",
            "/api/v1/Tester/jellyfin",
            "/api/v1/Settings/jellyfin",
        ]
    );
}

#[tokio::test]
async fn a_link_is_refused_where_ombi_holds_no_jellyfin_the_address_is_not_one_or_ombi_cannot_reach_it(
) {
    let held = held_at("jellyfin", 8096);
    let none = r#"{"enable":false,"servers":[]}"#;
    let (ombi, http, _kept) = scripted(vec![
        (200, none),
        (200, none),
        (200, held.as_str()),
        (200, "false"),
    ]);
    let at = Endpoint {
        host: "media".to_owned(),
        port: 8096,
        base: String::new(),
    };
    assert_eq!(
        refusal(Requests::media_server_link(&ombi).await),
        "Ombi reaches no Jellyfin yet"
    );
    assert_eq!(
        refusal(Requests::link_media_server(&ombi, &at, "key").await),
        "Ombi reaches no Jellyfin yet"
    );
    let unreached = Requests::link_media_server(&ombi, &at, "key").await;
    assert_eq!(refusal(unreached), "Ombi did not take what it was sent");
    let mut nowhere = at;
    nowhere.base = "no-slash".to_owned();
    assert!(
        refusal(Requests::link_media_server(&ombi, &nowhere, "key").await)
            .starts_with("that is not an address")
    );
    assert_eq!(http.requests().len(), 4);
}

#[test]
fn an_address_is_taken_apart_as_ombi_holds_one() {
    let reached = |secure, host: &str, port, base: &str| {
        Some(Reached {
            secure,
            host: host.to_owned(),
            port,
            base: base.to_owned(),
        })
    };
    assert_eq!(
        taken_apart("http://jellyfin:8096"),
        reached(false, "jellyfin", 8096, "")
    );
    assert_eq!(
        taken_apart("https://media.example.org/jellyfin/"),
        reached(true, "media.example.org", 443, "/jellyfin")
    );
    assert_eq!(
        taken_apart("http://jellyfin"),
        reached(false, "jellyfin", 80, "")
    );
    let long = format!("http://{}", "a".repeat(254));
    for refused in [
        "ftp://jellyfin",
        "http://jellyfin:0",
        "http://jellyfin:port",
        "http://-jellyfin:8096",
        "http://jelly..fin",
        "http://jellyfin/../up",
        "http://jellyfin/a b",
        "http://jelly_fin",
        "http://",
        long.as_str(),
    ] {
        assert_eq!(taken_apart(refused), None, "{refused}");
    }
}
