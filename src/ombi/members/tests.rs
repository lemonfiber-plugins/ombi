use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Failure, Requests};
use serde_json::{json, Value};

use super::super::testing::{body, paths, scripted, sent, JELLYFIN_ID, MEMBER};
use super::{holds, owner, same_identity, set, with_roles};

const OWNER_ID: &str = "c9d5c9d5c9d5c9d5c9d5c9d5c9d5c9d5";

const OTHER: &str = "b8e4b8e4b8e4b8e4b8e4b8e4b8e4b8e4";

const OWNER_ACCOUNT: &str = "1d2c0a3e-8f1b-4c6d-9e7a-1b2c3d4e5f60";

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

fn accounts() -> String {
    json!([
        {"id": JELLYFIN_ID, "username": "Member"},
        {"id": OWNER_ID, "username": "Owner"},
        {"id": OTHER, "username": "someone"},
    ])
    .to_string()
}

fn users(roles: &[(&str, bool)]) -> String {
    let claims: Vec<Value> = roles
        .iter()
        .map(|(value, enabled)| json!({"value": value, "enabled": enabled}))
        .collect();
    json!([
        {"id": OWNER_ACCOUNT, "userName": "Owner", "userType": 5,
         "claims": [{"value": "Admin", "enabled": true}]},
        {"id": MEMBER, "userName": "member", "userType": 5, "claims": claims},
        {"id": "2d2c0a3e-8f1b-4c6d-9e7a-1b2c3d4e5f60", "userName": "Member", "userType": 1, "claims": []},
    ])
    .to_string()
}

/// Both roles that let an account ask, held.
const ASKS: [(&str, bool); 2] = [("RequestMovie", true), ("RequestTv", true)];

/// What Ombi answers a link of a member missing among `before`, the accounts it holds: how
/// it imports as `settings`, and its accounts as `looks` in turn once the import was asked
/// for.
fn bringing_in<'a>(
    (accounts, before): (&'a str, &'a str),
    settings: &'a str,
    looks: &[&'a str],
) -> Vec<(u16, &'a str)> {
    let mut replies = vec![
        (200, accounts),
        (200, settings),
        (200, before),
        (200, "true"),
        (200, ""),
    ];
    replies.extend(looks.iter().map(|look| (200, *look)));
    replies.extend([(200, settings), (200, "true")]);
    replies
}

/// Each call `http` was sent, as its method and path.
fn calls(http: &lemonfiber_fixtures::http::Fake) -> Vec<(Method, String)> {
    sent(http)
        .into_iter()
        .map(|(method, path, _)| (method, path))
        .collect()
}

#[tokio::test(start_paused = true)]
async fn members_are_imported_alone_and_the_import_is_off_and_barring_everybody_after() {
    let (accounts, held) = (accounts(), users(&ASKS));
    let settings =
        r#"{"importJellyfinUsers":false,"bannedJellyfinUserIds":["old"],"defaultRoles":[]}"#;
    let (ombi, http, _kept) = scripted(bringing_in((&accounts, "[]"), settings, &[&held]));
    assert!(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()])
        .await
        .is_ok());
    assert_eq!(
        calls(&http),
        [
            (Method::Get, "/api/v1/Jellyfin/users"),
            (Method::Get, "/api/v1/Settings/UserManagement"),
            (Method::Get, "/api/v1/Identity/Users"),
            (Method::Post, "/api/v1/Settings/UserManagement"),
            (Method::Post, "/api/v1/Job/jellyfinuserimporter"),
            (Method::Get, "/api/v1/Identity/Users"),
            (Method::Get, "/api/v1/Settings/UserManagement"),
            (Method::Post, "/api/v1/Settings/UserManagement"),
        ]
        .map(|(method, path)| (method, path.to_owned()))
    );
    assert_eq!(
        body(&http, 3),
        json!({"importJellyfinUsers": true, "bannedJellyfinUserIds": [OWNER_ID, OTHER],
               "defaultRoles": ["RequestMovie", "RequestTv"]})
    );
    assert_eq!(
        body(&http, 7),
        json!({"importJellyfinUsers": false, "bannedJellyfinUserIds": [JELLYFIN_ID, OWNER_ID, OTHER], "defaultRoles": []})
    );
}

#[tokio::test(start_paused = true)]
async fn a_member_ombi_holds_is_barred_from_the_import_that_brings_another_in() {
    let (accounts, held) = (accounts(), users(&ASKS));
    let owner = json!([{"id": OWNER_ACCOUNT, "userName": "Owner", "userType": 5, "claims": []}])
        .to_string();
    let (ombi, http, _kept) = scripted(bringing_in((&accounts, &owner), "{}", &[&held]));
    assert!(
        Requests::link_members(&ombi, &[OWNER_ID.to_owned(), JELLYFIN_ID.to_owned()])
            .await
            .is_ok()
    );
    assert_eq!(
        body(&http, 3).get("bannedJellyfinUserIds"),
        Some(&json!([OWNER_ID, OTHER]))
    );
    assert_eq!(http.requests().len(), 8);
}

#[tokio::test]
async fn members_ombi_holds_already_import_nothing_and_an_import_left_on_is_turned_off() {
    let (accounts, held) = (accounts(), users(&[]));
    for (settings, asked) in [("{}", 3), (r#"{"importJellyfinUsers":true}"#, 4)] {
        let (ombi, http, _kept) = scripted(vec![
            (200, accounts.as_str()),
            (200, settings),
            (200, held.as_str()),
            (200, "true"),
        ]);
        assert!(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()])
            .await
            .is_ok());
        assert_eq!(http.requests().len(), asked, "{settings}");
        assert_eq!(imports(&http), 0);
    }
}

#[tokio::test(start_paused = true)]
async fn the_households_own_default_roles_are_kept_beside_asking_and_written_back() {
    let (accounts, held) = (accounts(), users(&ASKS));
    let mut replies = bringing_in(
        (&accounts, "[]"),
        r#"{"defaultRoles":["RequestTv","AutoApproveTv"]}"#,
        &[&held],
    );
    replies.truncate(6);
    replies.extend([
        (
            200,
            r#"{"defaultRoles":["RequestTv","AutoApproveTv","RequestMovie"],"movieRequestLimit":3}"#,
        ),
        (200, "true"),
    ]);
    let (ombi, http, _kept) = scripted(replies);
    assert!(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()])
        .await
        .is_ok());
    assert_eq!(
        body(&http, 3).get("defaultRoles"),
        Some(&json!(["RequestTv", "AutoApproveTv", "RequestMovie"]))
    );
    assert_eq!(
        body(&http, 7),
        json!({"importJellyfinUsers": false, "bannedJellyfinUserIds": [JELLYFIN_ID, OWNER_ID, OTHER],
               "defaultRoles": ["RequestTv", "AutoApproveTv"], "movieRequestLimit": 3})
    );
}

#[tokio::test(start_paused = true)]
async fn an_account_whose_import_ended_before_it_could_ask_is_let_ask() {
    let (accounts, held) = (accounts(), users(&[("RequestTv", true)]));
    let mut replies = bringing_in((&accounts, "[]"), "{}", &[&held, &held]);
    replies.splice(7..7, [(200, held.as_str()), (200, "true")]);
    let (ombi, http, _kept) = scripted(replies);
    assert!(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()])
        .await
        .is_ok());
    assert_eq!(imports(&http), 1);
    assert_eq!(
        body(&http, 8).get("claims"),
        Some(&json!([
            {"value": "RequestTv", "enabled": true},
            {"value": "RequestMovie", "enabled": true},
        ]))
    );
}

#[tokio::test(start_paused = true)]
async fn an_account_renamed_in_jellyfin_takes_its_new_name_and_is_given_no_role_it_was_without() {
    let monthly = r#"{"movieRequestLimit":5,"movieRequestLimitType":2}"#;
    let (accounts, held) = (accounts(), users(&[]));
    let renamed =
        json!([{"id": MEMBER, "userName": "before", "userType": 5, "claims": []}]).to_string();
    let (ombi, http, _kept) =
        scripted(bringing_in((&accounts, &renamed), monthly, &[&held, &held]));
    assert!(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()])
        .await
        .is_ok());
    assert_eq!(imports(&http), 1);
    assert!(!paths(&http).contains(&"/api/v1/Identity".to_owned()));
}

#[tokio::test(start_paused = true)]
async fn a_member_imported_into_a_household_counted_by_the_month_is_counted_by_the_month() {
    let monthly = r#"{"movieRequestLimit":5,"movieRequestLimitType":2,"episodeRequestLimit":5,"episodeRequestLimitType":2}"#;
    let (accounts, held) = (accounts(), users(&ASKS));
    let mut replies = bringing_in((&accounts, "[]"), monthly, &[&held]);
    replies.splice(6..6, [(200, held.as_str()), (200, "true")]);
    let (ombi, http, _kept) = scripted(replies);
    assert!(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()])
        .await
        .is_ok());
    let written: Vec<_> = calls(&http).into_iter().skip(6).take(2).collect();
    assert_eq!(
        written,
        [
            (Method::Get, "/api/v1/Identity/Users".to_owned()),
            (Method::Put, "/api/v1/Identity".to_owned()),
        ]
    );
    let dated = body(&http, 7);
    assert_eq!(dated.get("id"), Some(&json!(MEMBER)));
    assert_eq!(dated.get("movieRequestLimitType"), Some(&json!(2)));
    assert_eq!(dated.get("episodeRequestLimitType"), Some(&json!(2)));
}

#[tokio::test(start_paused = true)]
async fn an_imported_member_gone_before_their_period_is_written_is_refused() {
    let monthly = r#"{"movieRequestLimit":5,"movieRequestLimitType":2}"#;
    let (accounts, held) = (accounts(), users(&ASKS));
    let mut replies = bringing_in((&accounts, "[]"), monthly, &[&held]);
    replies.insert(6, (200, "[]"));
    let (ombi, http, _kept) = scripted(replies);
    assert_eq!(
        refusal(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()]).await),
        "that is not an account Ombi holds"
    );
    assert_eq!(http.requests().len(), 9);
}

/// What Ombi answers, its Jellyfin holding `account` alone, to each of `askings` of its
/// import and the two looks after it that find nobody.
fn finding_nobody(account: &str, askings: usize) -> Vec<(u16, &str)> {
    let mut replies = vec![(200, account), (200, "{}"), (200, "[]"), (200, "true")];
    for _ in 0..askings {
        replies.push((200, "true"));
        replies.extend([(200, "[]"); 2]);
    }
    replies
}

/// The Jellyfin account of the one member.
const ONE_MEMBER: &str = r#"[{"id":"a7f3a7f3a7f3a7f3a7f3a7f3a7f3a7f3","username":"Member"}]"#;

/// How many times `http` was asked for the import.
fn imports(http: &lemonfiber_fixtures::http::Fake) -> usize {
    paths(http)
        .iter()
        .filter(|path| path.ends_with("/Job/jellyfinuserimporter"))
        .count()
}

#[tokio::test(start_paused = true)]
async fn an_import_that_was_lost_is_asked_for_again_and_brings_the_member_in() {
    let held = users(&ASKS);
    let mut replies = finding_nobody(ONE_MEMBER, 1);
    replies.extend([
        (200, "true"),
        (200, held.as_str()),
        (200, "{}"),
        (200, "true"),
    ]);
    let (ombi, http, _kept) = scripted(replies);
    assert!(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()])
        .await
        .is_ok());
    assert_eq!(imports(&http), 2);
}

#[tokio::test(start_paused = true)]
async fn an_import_that_never_arrives_is_closed_and_refused_in_time_saying_how_often_it_was_asked()
{
    let mut replies = finding_nobody(ONE_MEMBER, 5);
    replies.extend([(200, "{}"), (200, "true")]);
    let (ombi, http, _kept) = scripted(replies);
    let started = tokio::time::Instant::now();
    assert_eq!(
        refusal(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()]).await),
        "Ombi was asked for its import again and again and still does not hold every account it \
         was to bring in"
    );
    assert!(started.elapsed() < crate::adapter::ANSWERED_WITHIN);
    assert_eq!(imports(&http), 5);
    assert_eq!(
        body(&http, http.requests().len() - 1),
        json!({"importJellyfinUsers": false, "bannedJellyfinUserIds": [JELLYFIN_ID]})
    );
}

#[tokio::test(start_paused = true)]
async fn a_member_brought_in_is_let_ask_once_though_another_never_arrives() {
    let monthly = r#"{"movieRequestLimit":5,"movieRequestLimitType":2}"#;
    let (accounts, bare, asks) = (accounts(), users(&[]), users(&ASKS));
    let mut replies = vec![
        (200, accounts.as_str()),
        (200, monthly),
        (200, "[]"),
        (200, "true"),
        (200, "true"),
        (200, bare.as_str()),
        (200, bare.as_str()),
        (200, bare.as_str()),
        (200, "true"),
    ];
    for _ in 0..4 {
        replies.push((200, "true"));
        replies.extend([(200, asks.as_str()); 2]);
    }
    replies.extend([(200, monthly), (200, "true")]);
    let (ombi, http, _kept) = scripted(replies);
    assert_eq!(
        refusal(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned(), OTHER.to_owned()]).await),
        "Ombi was asked for its import again and again and still does not hold every account it \
         was to bring in"
    );
    let written: Vec<usize> = calls(&http)
        .iter()
        .enumerate()
        .filter(|(_, (method, _))| *method == Method::Put)
        .map(|(nth, _)| nth)
        .collect();
    assert_eq!(written, [8]);
    let member = body(&http, 8);
    assert_eq!(member.get("id"), Some(&json!(MEMBER)));
    assert_eq!(member.get("movieRequestLimitType"), Some(&json!(2)));
    assert_eq!(
        member.get("claims"),
        Some(&json!([
            {"value": "RequestMovie", "enabled": true},
            {"value": "RequestTv", "enabled": true},
        ]))
    );
}

#[tokio::test(start_paused = true)]
async fn an_imported_account_ombi_lists_no_roles_for_is_refused_and_the_import_closed() {
    let held = json!([{"id": MEMBER, "userName": "member", "userType": 5}]).to_string();
    let mut replies = bringing_in((ONE_MEMBER, "[]"), "{}", &[&held, &held]);
    replies.insert(7, (200, held.as_str()));
    let (ombi, http, _kept) = scripted(replies);
    assert_eq!(
        refusal(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()]).await),
        "Ombi's account holds no roles"
    );
    assert_eq!(http.requests().len(), 10);
}

#[tokio::test(start_paused = true)]
async fn the_import_is_turned_off_again_however_it_went() {
    let (ombi, http, _kept) = scripted(vec![
        (200, accounts().as_str()),
        (200, "{}"),
        (200, "[]"),
        (200, "false"),
        (500, ""),
        (200, "true"),
    ]);
    assert_eq!(
        refusal(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()]).await),
        "Ombi did not take what it was sent"
    );
    assert_eq!(
        body(&http, 5),
        json!({"importJellyfinUsers": false, "bannedJellyfinUserIds": [JELLYFIN_ID, OWNER_ID, OTHER]})
    );
    let (ombi, http, _kept) = scripted(vec![
        (200, accounts().as_str()),
        (200, "{}"),
        (200, "[]"),
        (200, "true"),
        (500, ""),
        (200, "{}"),
        (200, "true"),
    ]);
    assert!(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()])
        .await
        .is_err());
    assert_eq!(
        sent(&http)
            .last()
            .map(|(method, path, _)| (*method, path.as_str())),
        Some((Method::Post, "/api/v1/Settings/UserManagement"))
    );
    let held = users(&ASKS);
    let (ombi, _http, _kept) = scripted(vec![
        (200, accounts().as_str()),
        (200, "{}"),
        (200, "[]"),
        (200, "true"),
        (200, "true"),
        (200, held.as_str()),
        (200, "{}"),
        (200, "false"),
    ]);
    assert_eq!(
        refusal(Requests::link_members(&ombi, &[JELLYFIN_ID.to_owned()]).await),
        "Ombi did not take what it was sent"
    );
}

#[tokio::test]
async fn no_member_to_link_asks_nothing() {
    let (ombi, http, _kept) = scripted(Vec::new());
    assert!(Requests::link_members(&ombi, &[]).await.is_ok());
    assert!(http.requests().is_empty());
}

#[tokio::test(start_paused = true)]
async fn an_owner_jellyfin_does_not_hold_or_ombi_does_not_import_is_refused() {
    let (ombi, _http, _kept) = scripted(vec![(200, "[]")]);
    assert_eq!(
        refusal(owner(&ombi, "Owner").await),
        "Jellyfin holds no account by the owner's name"
    );
    let mut replies = finding_nobody(
        r#"[{"id":"c9d5c9d5c9d5c9d5c9d5c9d5c9d5c9d5","username":"Owner"}]"#,
        5,
    );
    replies.extend([(200, "{}"), (200, "true")]);
    let (ombi, _http, _kept) = scripted(replies);
    assert_eq!(
        refusal(owner(&ombi, "owner").await),
        "Ombi was asked for its import again and again and still does not hold every account it \
         was to bring in"
    );
}

#[tokio::test]
async fn how_ombi_imports_must_be_settings_it_can_be_handed_back() {
    let (ombi, _http, _kept) = scripted(vec![
        (
            200,
            r#"[{"id":"c9d5c9d5c9d5c9d5c9d5c9d5c9d5c9d5","username":"Owner"}]"#,
        ),
        (200, "[]"),
    ]);
    assert_eq!(
        refusal(owner(&ombi, "Owner").await),
        "how Ombi imports its accounts is not in the shape expected"
    );
}

#[tokio::test]
async fn the_account_for_a_jellyfin_member_is_found_by_the_name_jellyfin_gives_them() {
    let approving = users(&[("AutoApproveMovie", true), ("AutoApproveTv", true)]);
    let asking = users(&[("AutoApproveMovie", true), ("AutoApproveTv", false)]);
    let (ombi, http, _kept) = scripted(vec![
        (200, accounts().as_str()),
        (200, approving.as_str()),
        (200, accounts().as_str()),
        (200, asking.as_str()),
        (200, accounts().as_str()),
        (200, asking.as_str()),
        (200, accounts().as_str()),
        (200, "[]"),
        (200, "[]"),
    ]);
    let dashed = "a7f3a7f3-a7f3-a7f3-a7f3-A7F3A7F3A7F3";
    assert_eq!(
        Requests::member_for(&ombi, JELLYFIN_ID).await.ok(),
        Some(Some(MEMBER.to_owned()))
    );
    let requesting = Requests::requesting(&ombi, dashed).await;
    assert!(requesting.as_ref().is_ok_and(|found| found
        .as_ref()
        .is_some_and(|found| found.id == MEMBER && !found.approves_own)));
    let owner = Requests::requesting(&ombi, OWNER_ID).await;
    assert!(owner
        .as_ref()
        .is_ok_and(|found| found.as_ref().is_some_and(|found| found.approves_own)));
    assert_eq!(Requests::member_for(&ombi, OTHER).await.ok(), Some(None));
    assert_eq!(Requests::member_for(&ombi, OTHER).await.ok(), Some(None));
    assert!(refusal(Requests::member_for(&ombi, "not-an-id").await)
        .starts_with("that is not an account"));
    assert_eq!(http.requests().len(), 9);
}

#[tokio::test]
async fn approving_their_own_holds_for_an_administrator_or_both_kinds() {
    let both = users(&[("AutoApproveMovie", true), ("AutoApproveTv", true)]);
    let (ombi, _http, _kept) = scripted(vec![(200, accounts().as_str()), (200, both.as_str())]);
    let found = Requests::requesting(&ombi, JELLYFIN_ID).await;
    assert!(found.is_ok_and(|found| found.is_some_and(|found| found.approves_own)));
}

#[tokio::test]
async fn a_removed_member_is_barred_from_the_import_before_their_account_is_taken_away() {
    let (ombi, http, _kept) = scripted(vec![
        (200, accounts().as_str()),
        (
            200,
            r#"{"importJellyfinUsers":true,"bannedJellyfinUserIds":[],"defaultRoles":[]}"#,
        ),
        (200, "true"),
        (200, r#"{"successful":true}"#),
    ]);
    assert!(Requests::remove_member(&ombi, MEMBER).await.is_ok());
    assert!(refusal(Requests::remove_member(&ombi, "../Users").await)
        .starts_with("that is not an account"));
    let asked: Vec<(Method, String)> = sent(&http)
        .into_iter()
        .map(|(method, path, _)| (method, path))
        .collect();
    assert_eq!(
        asked,
        [
            (Method::Get, "/api/v1/Jellyfin/users".to_owned()),
            (Method::Get, "/api/v1/Settings/UserManagement".to_owned()),
            (Method::Post, "/api/v1/Settings/UserManagement".to_owned()),
            (Method::Delete, format!("/api/v1/Identity/{MEMBER}")),
        ]
    );
    assert_eq!(
        body(&http, 2),
        json!({"importJellyfinUsers": false, "bannedJellyfinUserIds": [JELLYFIN_ID, OWNER_ID, OTHER], "defaultRoles": []})
    );
}

#[tokio::test]
async fn a_member_ombi_could_not_bar_keeps_their_account() {
    let (ombi, http, _kept) = scripted(vec![(200, accounts().as_str()), (200, "{}"), (500, "")]);
    assert!(Requests::remove_member(&ombi, MEMBER).await.is_err());
    assert!(!sent(&http)
        .iter()
        .any(|(method, _, _)| *method == Method::Delete));
}

#[tokio::test]
async fn roles_are_changed_only_on_an_account_ombi_holds_with_its_roles() {
    let (ombi, _http, _kept) = scripted(vec![
        (200, "[]"),
        (200, format!(r#"[{{"id":"{MEMBER}"}}]"#).as_str()),
    ]);
    assert_eq!(
        refusal(with_roles(&ombi, MEMBER, &|_| {}).await),
        "that is not an account Ombi holds"
    );
    assert_eq!(
        refusal(with_roles(&ombi, MEMBER, &|_| {}).await),
        "Ombi's account holds no roles"
    );
}

#[test]
fn a_role_is_switched_where_ombi_lists_it_and_added_where_it_does_not() {
    let mut claims = vec![
        json!({"value": "RequestTv", "enabled": false}),
        json!("odd"),
    ];
    set(&mut claims, "RequestTv", true);
    set(&mut claims, "RequestMovie", true);
    set(&mut claims, "odd", true);
    assert!(holds(&claims, "RequestTv") && holds(&claims, "RequestMovie"));
    assert_eq!(claims.len(), 4);
}

#[test]
fn an_identity_is_the_same_whatever_its_dashes_or_case() {
    assert!(same_identity(
        "A7F3A7F3-A7F3-A7F3-A7F3-A7F3A7F3A7F3",
        JELLYFIN_ID
    ));
    assert!(!same_identity(OTHER, JELLYFIN_ID));
}
