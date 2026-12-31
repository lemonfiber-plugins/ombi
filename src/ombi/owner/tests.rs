use std::os::unix::fs::PermissionsExt;
use std::sync::Arc;

use lemonfiber_fixtures::http::{Answer, Fake};
use lemonfiber_fixtures::support::FixedRandom;
use lemonfiber_ports::service::{Credential, Failure, IdentitySource, Protocol, Requests};
use serde_json::json;

use super::super::testing::{body, kept, ombi_in, paths, scripted, BASE, KEY};
use super::super::Ombi;
use super::{named, ACCOUNT, OWNER};

fn source() -> IdentitySource {
    IdentitySource {
        at: "http://jellyfin:8096".to_owned(),
        protocol: Protocol("jellyfin".to_owned()),
        credential: Some(Credential::UserPass {
            username: "owner".to_owned(),
            password: "a-password".to_owned(),
        }),
        members_sign_in: true,
    }
}

fn first_run() -> Vec<(u16, &'static str)> {
    vec![
        (401, ""),
        (200, r#"{"result":false}"#),
        (200, r#"{"result":true,"errors":[]}"#),
        (200, r#"{"access_token":"session"}"#),
        (
            200,
            r#"{"apiKey":"theirs","collectAnalyticData":true,"baseUrl":"/"}"#,
        ),
        (200, "true"),
    ]
}

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

#[tokio::test]
async fn an_ombi_already_answering_the_key_is_left_as_it_is() {
    let (ombi, http, _kept) = scripted(vec![(200, "{}")]);
    assert!(Requests::establish(&ombi, &source()).await.is_ok());
    assert_eq!(paths(&http), ["/api/v1/Settings/UserManagement"]);
}

#[tokio::test]
async fn a_fresh_ombi_runs_its_first_run_as_the_adapters_own_administrator_and_takes_the_key() {
    let (ombi, http, held) = scripted(first_run());
    assert!(Requests::establish(&ombi, &source()).await.is_ok());
    let made = "ab".repeat(32);
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Settings/UserManagement",
            "/api/v1/Status/Wizard",
            "/api/v1/Identity/Wizard",
            "/api/v1/Token",
            "/api/v1/Settings/ombi",
            "/api/v1/Settings/ombi",
        ]
    );
    assert_eq!(
        body(&http, 2),
        json!({"username": "lemonfiber", "password": made, "usePlexAdminAccount": false})
    );
    assert_eq!(
        body(&http, 3),
        json!({"username": "lemonfiber", "password": made, "rememberMe": false, "usePlexOAuth": false})
    );
    assert_eq!(
        body(&http, 5),
        json!({"apiKey": KEY, "collectAnalyticData": false, "baseUrl": "/"})
    );
    let asked = http.requests();
    assert!(asked.iter().skip(4).all(|one| one
        .headers
        .contains(&("Authorization".to_owned(), "Bearer session".to_owned()))
        && !one.headers.iter().any(|(name, _)| name == "ApiKey")));
    let at = held.path().join(ACCOUNT);
    let written: serde_json::Value = std::fs::read_to_string(&at)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    assert_eq!(written, json!({"username": "lemonfiber", "password": made}));
    assert!(std::fs::metadata(&at).is_ok_and(|held| held.permissions().mode() & 0o777 == 0o600));
}

#[tokio::test]
async fn the_account_kept_from_before_is_signed_in_with_and_a_first_run_made_is_not_made_again() {
    let replies = vec![
        (401, ""),
        (200, r#"{"result":true}"#),
        (200, r#"{"access_token":"session"}"#),
        (200, "{}"),
        (200, "true"),
    ];
    let (ombi, http, held) = scripted(replies);
    assert!(std::fs::write(
        held.path().join(ACCOUNT),
        r#"{"username":"lemonfiber","password":"kept-before"}"#
    )
    .is_ok());
    assert!(Requests::establish(&ombi, &source()).await.is_ok());
    assert!(!paths(&http).contains(&"/api/v1/Identity/Wizard".to_owned()));
    assert_eq!(body(&http, 2).get("password"), Some(&json!("kept-before")));
}

#[tokio::test]
async fn an_account_file_the_adapter_did_not_write_is_refused() {
    for written in ["{}", "not json"] {
        let (ombi, _http, held) = scripted(vec![(401, "")]);
        assert!(std::fs::write(held.path().join(ACCOUNT), written).is_ok());
        let refused = refusal(Requests::establish(&ombi, &source()).await);
        assert!(
            refused
                .starts_with("the adapter's own account on Ombi could not be read, made or kept: ")
                && refused.ends_with("is not in the shape the adapter writes"),
            "{refused}"
        );
    }
}

#[tokio::test]
async fn an_account_that_cannot_be_read_made_or_kept_is_refused() {
    let (ombi, _http, held) = scripted(vec![(401, "")]);
    assert!(std::fs::create_dir_all(held.path().join(ACCOUNT)).is_ok());
    let unread = refusal(Requests::establish(&ombi, &source()).await);
    assert!(
        unread.starts_with("the adapter's own account on Ombi could not be read, made or kept: "),
        "{unread}"
    );

    let http = Fake::in_turn(vec![Answer::reply(401, "")]);
    let fresh = kept();
    let random = Ombi::new(
        http.clone(),
        BASE,
        Arc::new(KEY.to_owned()),
        fresh.path(),
        Arc::new(FixedRandom(None)),
    );
    assert_eq!(
        refusal(Requests::establish(&random, &source()).await),
        "the adapter's own account on Ombi could not be read, made or kept: the system gave no randomness"
    );

    let http = Fake::in_turn(vec![Answer::reply(401, "")]);
    let sealed = kept();
    let shut = std::fs::set_permissions(sealed.path(), std::fs::Permissions::from_mode(0o500));
    assert!(shut.is_ok());
    let mut unnamed = source();
    unnamed.credential = None;
    let unkept = refusal(Requests::establish(&ombi_in(&http, &sealed), &unnamed).await);
    let opened = std::fs::set_permissions(sealed.path(), std::fs::Permissions::from_mode(0o700));
    assert!(opened.is_ok());
    assert!(
        unkept.starts_with("the adapter's own account on Ombi could not be read, made or kept: "),
        "{unkept}"
    );
}

#[tokio::test]
async fn what_stops_a_first_run_is_answered_as_it_stopped() {
    let (ombi, _http, _kept) = scripted(vec![(503, "")]);
    assert!(matches!(
        Requests::establish(&ombi, &source()).await,
        Err(Failure::Unavailable { .. })
    ));

    let (ombi, _http, _kept) = scripted(vec![
        (401, ""),
        (200, r#"{"result":false}"#),
        (
            200,
            r#"{"result":false,"errors":["Username is already taken"]}"#,
        ),
    ]);
    assert_eq!(
        refusal(Requests::establish(&ombi, &source()).await),
        "Username is already taken"
    );

    let (ombi, _http, _kept) = scripted(vec![
        (401, ""),
        (200, r#"{"result":true}"#),
        (200, r#"{"access_token":""}"#),
    ]);
    assert!(matches!(
        Requests::establish(&ombi, &source()).await,
        Err(Failure::Unauthorised { .. })
    ));

    let (ombi, _http, _kept) = scripted(vec![
        (401, ""),
        (200, r#"{"result":true}"#),
        (200, r#"{"access_token":"session"}"#),
        (200, "[]"),
    ]);
    assert_eq!(
        refusal(Requests::establish(&ombi, &source()).await),
        "Ombi's settings are not in the shape expected"
    );
}

#[tokio::test]
async fn the_owner_establish_signs_in_as_is_kept_by_name_and_nothing_else() {
    let (ombi, _http, held) = scripted(vec![(200, "{}")]);
    assert_eq!(named(&ombi).await.ok(), Some(None));
    assert!(Requests::establish(&ombi, &source()).await.is_ok());
    assert_eq!(named(&ombi).await.ok(), Some(Some("owner".to_owned())));
    let written = std::fs::read_to_string(held.path().join(OWNER)).unwrap_or_default();
    assert!(!written.contains("a-password"), "{written}");

    let (keyed, _http, held) = scripted(vec![(200, "{}")]);
    let mut key = source();
    key.credential = Some(Credential::ApiKey("a-key".to_owned()));
    assert!(Requests::establish(&keyed, &key).await.is_ok());
    assert!(!held.path().join(OWNER).exists());
}

#[tokio::test]
async fn an_owners_name_that_cannot_be_kept_or_read_is_refused() {
    let http = Fake::in_turn(vec![Answer::reply(200, "{}")]);
    let sealed = kept();
    let shut = std::fs::set_permissions(sealed.path(), std::fs::Permissions::from_mode(0o500));
    assert!(shut.is_ok());
    let unkept = refusal(Requests::establish(&ombi_in(&http, &sealed), &source()).await);
    let opened = std::fs::set_permissions(sealed.path(), std::fs::Permissions::from_mode(0o700));
    assert!(opened.is_ok());
    assert!(
        unkept.starts_with("the owner's name could not be read or kept: "),
        "{unkept}"
    );

    let (ombi, _http, held) = scripted(Vec::new());
    assert!(std::fs::create_dir_all(held.path().join(OWNER)).is_ok());
    let unread = refusal(named(&ombi).await);
    assert!(
        unread.starts_with("the owner's name could not be read or kept: "),
        "{unread}"
    );

    let (ombi, _http, held) = scripted(Vec::new());
    assert!(std::fs::write(held.path().join(OWNER), "not json").is_ok());
    let garbled = refusal(named(&ombi).await);
    assert!(
        garbled.starts_with("the owner's name could not be read or kept: ")
            && garbled.ends_with("is not in the shape the adapter writes"),
        "{garbled}"
    );
    assert!(std::fs::write(held.path().join(OWNER), "{}").is_ok());
    assert_eq!(named(&ombi).await.ok(), Some(None));
}

/// Ombi is due the owner's name until it is kept, asks Ombi nothing for that, and is put
/// right without a credential once it is.
#[tokio::test]
async fn the_owner_is_due_until_their_name_is_kept() {
    let unnamed = IdentitySource {
        credential: None,
        ..source()
    };
    let (ombi, http, _kept) = scripted(vec![(200, "{}"), (200, "{}")]);
    assert_eq!(ombi.owner_due(&unnamed).await.ok(), Some(true));
    let plex = IdentitySource {
        protocol: Protocol("plex".to_owned()),
        ..unnamed.clone()
    };
    assert_eq!(ombi.owner_due(&plex).await.ok(), Some(false));
    assert!(http.requests().is_empty());

    assert!(Requests::establish(&ombi, &source()).await.is_ok());

    assert_eq!(ombi.owner_due(&unnamed).await.ok(), Some(false));
    assert!(Requests::establish(&ombi, &unnamed).await.is_ok());
    assert_eq!(named(&ombi).await.ok().flatten().as_deref(), Some("owner"));
}

/// A name that cannot be made out is due again, and handing it over puts it right.
#[tokio::test]
async fn a_damaged_name_is_due_again_and_is_put_right() {
    let (ombi, _, held) = scripted(vec![(200, "{}")]);
    for damaged in ["{", r#"{"username":""}"#] {
        assert!(std::fs::write(held.path().join(OWNER), damaged).is_ok());
        assert_eq!(
            ombi.owner_due(&source()).await.ok(),
            Some(true),
            "{damaged}"
        );
    }
    assert!(Requests::establish(&ombi, &source()).await.is_ok());
    assert_eq!(ombi.owner_due(&source()).await.ok(), Some(false));
}

/// **An owner who is not due a sign-in is signed in nowhere**, though Ombi is made to answer
/// its key without a credential: only the adapter's own account is used for that.
#[tokio::test]
async fn an_owner_not_due_a_sign_in_is_signed_in_nowhere() {
    let unnamed = IdentitySource {
        credential: None,
        ..source()
    };
    let (ombi, http, held) = scripted(first_run());
    assert!(std::fs::write(held.path().join(OWNER), r#"{"username":"owner"}"#).is_ok());
    assert_eq!(ombi.owner_due(&unnamed).await.ok(), Some(false));
    assert!(Requests::establish(&ombi, &unnamed).await.is_ok());
    assert_eq!(body(&http, 2).get("username"), Some(&json!("lemonfiber")));
    assert_eq!(body(&http, 3).get("username"), Some(&json!("lemonfiber")));
    assert_eq!(named(&ombi).await.ok().flatten().as_deref(), Some("owner"));
}

/// **Ombi is said to have no owner only where it says so itself**: not where the key is
/// refused, not while it starts, and not over an answer that leaves it out.
#[tokio::test]
async fn ombi_has_no_owner_only_where_it_says_so_itself() {
    for (status, answer, owned) in [
        (200, r#"{"result":false}"#, Some(false)),
        (200, r#"{"result":true}"#, Some(true)),
        (200, "{}", None),
        (200, "starting", None),
        (401, "", None),
        (503, "", None),
    ] {
        let (ombi, http, _kept) = scripted(vec![(status, answer)]);
        assert_eq!(ombi.owned().await.ok(), owned, "{status} {answer}");
        assert_eq!(paths(&http), ["/api/v1/Status/Wizard"]);
        assert!(http.requests().iter().all(|one| one.headers.is_empty()));
    }
}
