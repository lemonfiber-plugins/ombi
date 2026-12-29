use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{
    Approving, Asking, Failure, Headroom, Holding, Left, Quota, Requests,
};
use serde_json::{json, Value};

use super::super::testing::{body, paths, scripted, sent, MEMBER};
use super::super::TELEVISION;
use super::{counted, days_of, under};

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

fn account(claims: &[(&str, bool)], extra: &Value) -> String {
    let mut account = json!({
        "id": MEMBER,
        "userName": "member",
        "claims": claims.iter().map(|(value, enabled)| json!({"value": value, "enabled": enabled})).collect::<Vec<_>>(),
    });
    if let (Some(fields), Some(more)) = (account.as_object_mut(), extra.as_object()) {
        fields.extend(more.clone());
    }
    json!([account]).to_string()
}

#[tokio::test]
async fn what_the_household_may_ask_for_is_ombis_default_roles_and_limits() {
    let (ombi, _http, _kept) = scripted(vec![
        (
            200,
            r#"{"defaultRoles":["RequestMovie","AutoApproveMovie","AutoApproveTv"],"movieRequestLimit":5,"movieRequestLimitType":1}"#,
        ),
        (
            200,
            r#"{"defaultRoles":["AutoApproveMovie"],"movieRequestLimit":0}"#,
        ),
    ]);
    assert_eq!(
        ombi.asking().await.ok(),
        Some(Asking {
            approves_own: true,
            quota: Some(Quota {
                requests: 5,
                days: 7
            })
        })
    );
    assert_eq!(
        ombi.asking().await.ok(),
        Some(Asking {
            approves_own: false,
            quota: None
        })
    );
}

#[tokio::test]
async fn setting_what_the_household_may_ask_for_writes_both_halves_and_keeps_the_rest() {
    let held = r#"{"defaultRoles":["RequestMovie","AutoApproveTv"],"importJellyfinUsers":true}"#;
    let (ombi, http, _kept) = scripted(vec![
        (200, held),
        (200, "[]"),
        (200, "true"),
        (200, held),
        (200, "[]"),
        (200, "true"),
        (200, "[]"),
    ]);
    let monthly = Asking {
        approves_own: true,
        quota: Some(Quota {
            requests: 3,
            days: 30,
        }),
    };
    assert!(ombi.set_asking(&monthly).await.is_ok());
    assert_eq!(
        body(&http, 2),
        json!({"defaultRoles": ["RequestMovie", "AutoApproveMovie", "AutoApproveTv"],
               "importJellyfinUsers": true,
               "movieRequestLimit": 3, "episodeRequestLimit": 3,
               "movieRequestLimitType": 2, "episodeRequestLimitType": 2})
    );
    assert!(ombi
        .set_asking(&Asking {
            approves_own: false,
            quota: None
        })
        .await
        .is_ok());
    assert_eq!(
        body(&http, 5),
        json!({"defaultRoles": ["RequestMovie"], "importJellyfinUsers": true,
               "movieRequestLimit": 0, "episodeRequestLimit": 0})
    );
    assert_eq!(
        refusal(
            ombi.set_asking(&Asking {
                approves_own: false,
                quota: None
            })
            .await
        ),
        "what the household may ask for is not in the shape expected"
    );
}

const WEEKLY: Asking = Asking {
    approves_own: true,
    quota: Some(Quota {
        requests: 5,
        days: 7,
    }),
};

fn imported(id: &str, claims: &Value, extra: &Value) -> Value {
    let mut account = json!({"id": id, "userName": id, "userType": 5, "claims": claims});
    if let (Some(fields), Some(more)) = (account.as_object_mut(), extra.as_object()) {
        fields.extend(more.clone());
    }
    account
}

fn weekly_five() -> Value {
    json!({"movieRequestLimit": 5, "episodeRequestLimit": 5,
           "movieRequestLimitType": 1, "episodeRequestLimitType": 1})
}

#[tokio::test]
async fn a_change_to_what_the_household_may_ask_for_reaches_every_member_still_under_it() {
    let held = json!([
        imported(MEMBER, &json!([{"value": "RequestMovie", "enabled": true},
                                 {"value": "AutoApproveMovie", "enabled": false}]), &json!({})),
        imported("own", &json!([{"value": "RequestMovie", "enabled": true}]),
                 &json!({"movieRequestLimit": 2, "movieRequestLimitType": 0})),
        imported("approving", &json!([{"value": "RequestMovie", "enabled": true},
                                      {"value": "AutoApproveMovie", "enabled": true}]), &json!({})),
        {"id": "local", "userName": "lemonfiber", "userType": 1,
         "claims": [{"value": "RequestMovie", "enabled": true}]},
        "not an account",
        {"id": "roleless", "userName": "other", "userType": 5},
    ])
    .to_string();
    let (ombi, http, _kept) = scripted(vec![
        (200, "{}"),
        (200, held.as_str()),
        (200, "true"),
        (200, "true"),
    ]);
    assert!(ombi.set_asking(&WEEKLY).await.is_ok());
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Settings/UserManagement",
            "/api/v1/Identity/Users",
            "/api/v1/Identity",
            "/api/v1/Settings/UserManagement",
        ]
    );
    assert_eq!(
        body(&http, 2),
        imported(
            MEMBER,
            &json!([{"value": "RequestMovie", "enabled": true},
                    {"value": "AutoApproveMovie", "enabled": true},
                    {"value": "AutoApproveTv", "enabled": false}]),
            &weekly_five()
        )
    );
}

#[tokio::test]
async fn turning_approval_off_takes_away_every_approval_the_household_granted() {
    let household = r#"{"defaultRoles":["AutoApproveMovie","AutoApproveTv"]}"#;
    let held = json!([imported(
        MEMBER,
        &json!([{"value": "RequestMovie", "enabled": true},
                {"value": "AutoApproveMovie", "enabled": true}]),
        &json!({})
    )])
    .to_string();
    let (ombi, http, _kept) = scripted(vec![
        (200, household),
        (200, held.as_str()),
        (200, "true"),
        (200, "true"),
    ]);
    assert!(ombi
        .set_asking(&Asking {
            approves_own: false,
            quota: None
        })
        .await
        .is_ok());
    assert_eq!(
        body(&http, 2),
        imported(
            MEMBER,
            &json!([{"value": "RequestMovie", "enabled": true},
                    {"value": "AutoApproveMovie", "enabled": false},
                    {"value": "AutoApproveTv", "enabled": false}]),
            &json!({"movieRequestLimit": 0, "episodeRequestLimit": 0})
        )
    );
}

#[tokio::test]
async fn a_change_that_failed_part_way_reaches_every_member_when_made_again() {
    let asking = json!([{"value": "RequestTv", "enabled": true}]);
    let moved = json!([{"value": "RequestTv", "enabled": true},
                       {"value": "AutoApproveMovie", "enabled": false},
                       {"value": "AutoApproveTv", "enabled": true}]);
    let first = json!([
        imported("first", &asking, &json!({})),
        imported("second", &asking, &json!({})),
    ])
    .to_string();
    let again = json!([
        imported("first", &moved, &weekly_five()),
        imported("second", &asking, &json!({})),
    ])
    .to_string();
    let (ombi, http, _kept) = scripted(vec![
        (200, "{}"),
        (200, first.as_str()),
        (200, "true"),
        (200, "false"),
        (200, "{}"),
        (200, again.as_str()),
        (200, "true"),
        (200, "true"),
    ]);
    assert_eq!(
        refusal(ombi.set_asking(&WEEKLY).await),
        "Ombi did not take what it was sent"
    );
    assert!(ombi.set_asking(&WEEKLY).await.is_ok());
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Settings/UserManagement",
            "/api/v1/Identity/Users",
            "/api/v1/Identity",
            "/api/v1/Identity",
            "/api/v1/Settings/UserManagement",
            "/api/v1/Identity/Users",
            "/api/v1/Identity",
            "/api/v1/Settings/UserManagement",
        ]
    );
    assert_eq!(body(&http, 6), imported("second", &moved, &weekly_five()));
    assert_eq!(
        body(&http, 7),
        json!({"defaultRoles": ["AutoApproveMovie", "AutoApproveTv"],
               "movieRequestLimit": 5, "episodeRequestLimit": 5,
               "movieRequestLimitType": 1, "episodeRequestLimitType": 1})
    );
}

#[tokio::test]
async fn a_held_member_stays_held_without_approving_their_own_and_an_administrator_is_untouched() {
    let held = json!([
        imported(
            "held",
            &json!([{"value": "RequestMovie", "enabled": false},
                                 {"value": "RequestTv", "enabled": false}]),
            &json!({})
        ),
        imported(
            "admin",
            &json!([{"value": "Admin", "enabled": true},
                                  {"value": "RequestMovie", "enabled": true}]),
            &json!({})
        ),
    ])
    .to_string();
    let (ombi, http, _kept) = scripted(vec![
        (200, "{}"),
        (200, held.as_str()),
        (200, "true"),
        (200, "true"),
    ]);
    assert!(ombi.set_asking(&WEEKLY).await.is_ok());
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Settings/UserManagement",
            "/api/v1/Identity/Users",
            "/api/v1/Identity",
            "/api/v1/Settings/UserManagement",
        ]
    );
    assert_eq!(
        body(&http, 2),
        imported(
            "held",
            &json!([{"value": "RequestMovie", "enabled": false},
                    {"value": "RequestTv", "enabled": false},
                    {"value": "AutoApproveMovie", "enabled": false},
                    {"value": "AutoApproveTv", "enabled": false}]),
            &weekly_five()
        )
    );
}

#[tokio::test]
async fn a_member_held_under_the_household_gets_its_quota_and_no_approval_it_lacked() {
    let before = json!([imported(
        MEMBER,
        &json!([{"value": "RequestMovie", "enabled": true}]),
        &json!({})
    )])
    .to_string();
    let during = json!([imported(
        MEMBER,
        &json!([{"value": "RequestMovie", "enabled": false}]),
        &weekly_five()
    )])
    .to_string();
    let now = r#"{"defaultRoles":["AutoApproveMovie","AutoApproveTv"],"movieRequestLimit":5,"movieRequestLimitType":1}"#;
    let (ombi, http, _kept) = scripted(vec![
        (200, before.as_str()),
        (200, "{}"),
        (200, "true"),
        (200, now),
        (200, during.as_str()),
        (200, "true"),
    ]);
    let holding = ombi.hold_requests(MEMBER).await;
    assert!(holding
        .as_ref()
        .is_ok_and(|holding| holding.taken == 0b1_0000_0001));
    let Ok(holding) = holding else {
        return;
    };
    assert!(ombi.release_requests(MEMBER, holding).await.is_ok());
    assert_eq!(
        body(&http, 5),
        imported(
            MEMBER,
            &json!([{"value": "RequestMovie", "enabled": true},
                    {"value": "AutoApproveMovie", "enabled": false},
                    {"value": "AutoApproveTv", "enabled": false}]),
            &weekly_five()
        )
    );
}

#[tokio::test]
async fn a_member_held_approving_their_own_under_the_household_approves_again_when_released() {
    let approving = json!([{"value": "RequestMovie", "enabled": true},
                           {"value": "AutoApproveMovie", "enabled": true}]);
    let before = json!([imported(MEMBER, &approving, &weekly_five())]).to_string();
    let during = json!([imported(
        MEMBER,
        &json!([{"value": "RequestMovie", "enabled": false},
                {"value": "AutoApproveMovie", "enabled": false}]),
        &weekly_five()
    )])
    .to_string();
    let household = r#"{"defaultRoles":["AutoApproveMovie","AutoApproveTv"],"movieRequestLimit":5,"movieRequestLimitType":1}"#;
    let (ombi, http, _kept) = scripted(vec![
        (200, before.as_str()),
        (200, household),
        (200, "true"),
        (200, household),
        (200, during.as_str()),
        (200, "true"),
    ]);
    let holding = ombi.hold_requests(MEMBER).await;
    assert!(holding
        .as_ref()
        .is_ok_and(|holding| holding.taken == 0b1_0001_0001));
    let Ok(holding) = holding else {
        return;
    };
    assert!(ombi.release_requests(MEMBER, holding).await.is_ok());
    assert_eq!(
        body(&http, 5),
        imported(
            MEMBER,
            &json!([{"value": "RequestMovie", "enabled": true},
                    {"value": "AutoApproveMovie", "enabled": true},
                    {"value": "AutoApproveTv", "enabled": false}]),
            &weekly_five()
        )
    );
}

#[tokio::test]
async fn a_member_given_a_quota_of_their_own_while_held_keeps_it_when_released() {
    let before = json!([imported(
        MEMBER,
        &json!([{"value": "RequestMovie", "enabled": true}]),
        &json!({})
    )])
    .to_string();
    let during = json!([imported(
        MEMBER,
        &json!([{"value": "RequestMovie", "enabled": false}]),
        &json!({})
    )])
    .to_string();
    let daily = json!({"movieRequestLimit": 2, "episodeRequestLimit": 2,
                       "movieRequestLimitType": 0, "episodeRequestLimitType": 0});
    let own = json!([imported(
        MEMBER,
        &json!([{"value": "RequestMovie", "enabled": false}]),
        &daily
    )])
    .to_string();
    let now = r#"{"defaultRoles":["AutoApproveMovie","AutoApproveTv"],"movieRequestLimit":5,"movieRequestLimitType":1}"#;
    let (ombi, http, _kept) = scripted(vec![
        (200, before.as_str()),
        (200, "{}"),
        (200, "true"),
        (200, during.as_str()),
        (200, "true"),
        (200, now),
        (200, own.as_str()),
        (200, "true"),
    ]);
    let holding = ombi.hold_requests(MEMBER).await;
    assert!(holding.is_ok());
    let Ok(holding) = holding else {
        return;
    };
    assert!(ombi
        .set_quota(
            MEMBER,
            Some(Quota {
                requests: 2,
                days: 1
            })
        )
        .await
        .is_ok());
    assert!(ombi.release_requests(MEMBER, holding).await.is_ok());
    assert_eq!(
        body(&http, 7),
        imported(
            MEMBER,
            &json!([{"value": "RequestMovie", "enabled": true}]),
            &daily
        )
    );
}

#[tokio::test]
async fn an_account_holding_no_roles_is_given_the_households_quota_alone() {
    let (ombi, _http, _kept) = scripted(Vec::new());
    let bare = json!({"id": MEMBER, "userType": 5});
    let Some(bare) = bare.as_object().cloned() else {
        return;
    };
    assert_eq!(
        under(&ombi, bare, &WEEKLY).map(Value::Object).ok(),
        Some(imported_bare())
    );
}

fn imported_bare() -> Value {
    let mut account = json!({"id": MEMBER, "userType": 5});
    if let (Some(fields), Some(limits)) = (account.as_object_mut(), weekly_five().as_object()) {
        fields.extend(limits.clone());
    }
    account
}

#[tokio::test]
async fn an_identity_ombi_never_makes_is_refused_before_ombi_is_asked() {
    let (ombi, http, _kept) = scripted(Vec::new());
    assert_eq!(
        refusal(ombi.left("../Settings").await),
        "that is not an account Ombi holds"
    );
    assert!(http.requests().is_empty());
}

#[tokio::test]
async fn a_period_ombi_does_not_count_over_is_refused_and_nothing_written() {
    let (ombi, http, _kept) = scripted(vec![(200, "{}")]);
    let fortnight = Asking {
        approves_own: false,
        quota: Some(Quota {
            requests: 3,
            days: 14,
        }),
    };
    assert_eq!(
        refusal(ombi.set_asking(&fortnight).await),
        "Ombi counts requests over one day, seven or thirty, and no other"
    );
    assert_eq!(http.requests().len(), 1);
}

#[tokio::test]
async fn what_a_member_has_left_is_ombis_own_count() {
    let counted = json!({
        "movieRequestQuota": {"hasLimit": true, "limit": 5, "remaining": 2},
        "movieRequestLimitType": 0,
        "episodeRequestQuota": {"hasLimit": false, "limit": 0, "remaining": 0},
    });
    let (ombi, _http, _kept) = scripted(vec![(200, account(&[], &counted).as_str()), (200, "[]")]);
    assert_eq!(
        ombi.left(MEMBER).await.ok(),
        Some(Headroom {
            films: Left {
                limit: Some(5),
                used: 3,
                days: Some(1)
            },
            television: Left::default(),
        })
    );
    assert_eq!(
        refusal(ombi.left(MEMBER).await),
        "that is not an account Ombi holds"
    );
}

#[tokio::test]
async fn a_members_own_quota_is_written_on_their_account_and_taken_away_to_the_households() {
    let held = account(&[], &json!({"movieRequestLimit": 1}));
    let (ombi, http, _kept) = scripted(vec![
        (200, held.as_str()),
        (200, r#"{"successful":true}"#),
        (200, r#"{"movieRequestLimit":4,"movieRequestLimitType":1}"#),
        (200, held.as_str()),
        (200, r#"{"successful":true}"#),
        (200, "[]"),
        (200, r#"["odd"]"#),
    ]);
    assert!(ombi
        .set_quota(
            MEMBER,
            Some(Quota {
                requests: 2,
                days: 1
            })
        )
        .await
        .is_ok());
    let first = body(&http, 1);
    assert_eq!(
        [
            first.get("movieRequestLimit"),
            first.get("episodeRequestLimit"),
            first.get("movieRequestLimitType")
        ],
        [Some(&json!(2)), Some(&json!(2)), Some(&json!(0))]
    );
    assert!(ombi.set_quota(MEMBER, None).await.is_ok());
    let second = body(&http, 4);
    assert_eq!(
        [
            second.get("movieRequestLimit"),
            second.get("episodeRequestLimitType")
        ],
        [Some(&json!(4)), Some(&json!(1))]
    );
    assert_eq!(
        refusal(
            ombi.set_quota(
                MEMBER,
                Some(Quota {
                    requests: 2,
                    days: 1
                })
            )
            .await
        ),
        "that is not an account Ombi holds"
    );
    assert_eq!(
        refusal(
            ombi.set_quota(
                MEMBER,
                Some(Quota {
                    requests: 2,
                    days: 1
                })
            )
            .await
        ),
        "that is not an account Ombi holds"
    );
    assert_eq!(
        sent(&http)
            .get(1)
            .map(|(method, path, _)| (*method, path.clone())),
        Some((Method::Put, "/api/v1/Identity".to_owned()))
    );
}

#[tokio::test]
async fn an_account_asking_for_nothing_is_never_made_to_approve_its_own() {
    let held = account(&[("RequestMovie", false), ("RequestTv", false)], &json!({}));
    let (ombi, http, _kept) = scripted(vec![(200, held.as_str()), (200, r#"{"successful":true}"#)]);
    assert!(ombi.approves_own(MEMBER, true).await.is_ok());
    assert_eq!(
        body(&http, 1).get("claims"),
        Some(&json!([
            {"value": "RequestMovie", "enabled": false},
            {"value": "RequestTv", "enabled": false},
            {"value": "AutoApproveMovie", "enabled": false},
            {"value": "AutoApproveTv", "enabled": false},
        ]))
    );
}

#[tokio::test]
async fn approving_their_own_is_both_auto_approve_roles() {
    let held = account(
        &[("AutoApproveMovie", true), ("RequestTv", true)],
        &json!({}),
    );
    let (ombi, http, _kept) = scripted(vec![
        (200, held.as_str()),
        (200, r#"{"successful":true}"#),
        (200, held.as_str()),
        (200, r#"{"successful":true}"#),
    ]);
    assert!(ombi.approves_own(MEMBER, true).await.is_ok());
    assert_eq!(
        body(&http, 1).get("claims"),
        Some(&json!([
            {"value": "AutoApproveMovie", "enabled": true},
            {"value": "RequestTv", "enabled": true},
            {"value": "AutoApproveTv", "enabled": true},
        ]))
    );
    assert!(Requests::approval_first(&ombi, MEMBER).await.is_ok());
    assert_eq!(
        body(&http, 3).get("claims"),
        Some(&json!([
            {"value": "AutoApproveMovie", "enabled": false},
            {"value": "RequestTv", "enabled": true},
            {"value": "AutoApproveTv", "enabled": false},
        ]))
    );
}

#[tokio::test]
async fn a_request_is_approved_or_declined_by_its_kind() {
    let (ombi, http, _kept) = scripted(vec![
        (200, r#"{"result":true}"#),
        (200, r#"{"result":true}"#),
        (200, r#"{"result":true}"#),
        (
            200,
            r#"{"result":false,"errorMessage":"Request does not exist"}"#,
        ),
    ]);
    assert!(ombi.decide(3, true).await.is_ok());
    assert!(ombi.decide(3, false).await.is_ok());
    assert!(ombi.decide(7 + TELEVISION, true).await.is_ok());
    assert_eq!(
        refusal(ombi.decide(9 + TELEVISION, false).await),
        "Request does not exist"
    );
    assert_eq!(
        refusal(ombi.decide(0, true).await),
        "Ombi files no request by that number"
    );
    assert_eq!(
        sent(&http),
        [
            (
                Method::Post,
                "/api/v1/Request/movie/approve".to_owned(),
                Some(json!({"id": 3, "is4K": false}).to_string())
            ),
            (
                Method::Put,
                "/api/v1/Request/movie/deny".to_owned(),
                Some(json!({"id": 3, "is4K": false, "reason": ""}).to_string())
            ),
            (
                Method::Post,
                "/api/v1/Request/tv/approve".to_owned(),
                Some(json!({"id": 7}).to_string())
            ),
            (
                Method::Put,
                "/api/v1/Request/tv/deny".to_owned(),
                Some(json!({"id": 9, "reason": ""}).to_string())
            ),
        ]
    );
}

#[tokio::test]
async fn holding_a_member_back_takes_every_asking_role_and_gives_back_exactly_those() {
    let held = account(
        &[
            ("RequestMovie", true),
            ("RequestTv", false),
            ("AutoApproveTv", true),
            ("ManageOwnRequests", true),
        ],
        &json!({}),
    );
    let (ombi, http, _kept) = scripted(vec![
        (200, held.as_str()),
        (200, "{}"),
        (200, r#"{"successful":true}"#),
        (200, held.as_str()),
        (200, r#"{"successful":true}"#),
    ]);
    let holding = ombi.hold_requests(MEMBER).await;
    assert!(holding
        .as_ref()
        .is_ok_and(|holding| holding.taken == 0b10_0001));
    let taken = body(&http, 2);
    let held_back: Vec<bool> = ["RequestMovie", "AutoApproveTv", "ManageOwnRequests"]
        .iter()
        .map(|role| {
            taken
                .get("claims")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .any(|claim| {
                    claim.get("value") == Some(&json!(role))
                        && claim.get("enabled") == Some(&json!(true))
                })
        })
        .collect();
    assert_eq!(held_back, [false, false, true]);
    assert!(ombi
        .release_requests(MEMBER, Holding { taken: 0b10_0001 })
        .await
        .is_ok());
    let given = body(&http, 4);
    let back = given
        .get("claims")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    assert!(
        back.contains(&json!({"value": "RequestMovie", "enabled": true}))
            && back.contains(&json!({"value": "AutoApproveTv", "enabled": true}))
            && back.contains(&json!({"value": "RequestTv", "enabled": false}))
    );
}

/// What may be taken is what holding the member back takes, the household followed or not,
/// and saying so writes nothing.
#[tokio::test]
async fn what_somebody_may_ask_for_is_what_holding_them_back_takes_and_nothing_is_written() {
    let asks = json!([{"value": "RequestMovie", "enabled": true}]);
    let own = json!([imported(MEMBER, &asks, &json!({"movieRequestLimit": 2}))]).to_string();
    let following = json!([imported(MEMBER, &asks, &json!({}))]).to_string();
    for (held, taken) in [(own, 1), (following, 0b1_0000_0001)] {
        let (ombi, http, _kept) = scripted(vec![
            (200, held.as_str()),
            (200, "{}"),
            (200, held.as_str()),
            (200, "{}"),
            (200, "true"),
        ]);
        let may = ombi.may_ask(MEMBER).await.ok().map(|held| held.taken);
        let read = paths(&http);
        let takes = ombi.hold_requests(MEMBER).await.ok().map(|held| held.taken);
        assert_eq!((may, takes), (Some(taken), Some(taken)));
        assert_eq!(
            read,
            ["/api/v1/Identity/Users", "/api/v1/Settings/UserManagement"]
        );
        let mut asked = http.requests().into_iter().take(read.len());
        assert!(asked.all(|one| one.body.is_none()));
    }
}

#[tokio::test]
async fn a_member_is_held_back_even_where_the_household_cannot_be_read() {
    let held = json!([imported(
        MEMBER,
        &json!([{"value": "RequestMovie", "enabled": true}]),
        &json!({})
    )])
    .to_string();
    let (ombi, http, _kept) = scripted(vec![(200, held.as_str()), (500, ""), (200, "true")]);
    assert!(ombi
        .hold_requests(MEMBER)
        .await
        .is_ok_and(|holding| holding.taken == 1));
    assert_eq!(
        body(&http, 2),
        imported(
            MEMBER,
            &json!([{"value": "RequestMovie", "enabled": false}]),
            &json!({})
        )
    );
}

#[tokio::test]
async fn nothing_is_taken_from_an_administrator_one_already_held_back_or_nobody() {
    let admin = account(&[("Admin", true), ("RequestMovie", true)], &json!({}));
    let bare = account(&[("RequestMovie", false)], &json!({}));
    let (ombi, http, _kept) = scripted(vec![
        (200, admin.as_str()),
        (200, bare.as_str()),
        (200, "[]"),
        (200, "[]"),
        (200, admin.as_str()),
        (200, bare.as_str()),
        (200, "[]"),
    ]);
    for _ in 0..3 {
        assert!(ombi
            .hold_requests(MEMBER)
            .await
            .is_ok_and(|holding| !holding.anything()));
    }
    assert!(ombi
        .release_requests(MEMBER, Holding::default())
        .await
        .is_ok());
    assert!(ombi
        .release_requests(MEMBER, Holding { taken: 1 })
        .await
        .is_ok());
    for _ in 0..3 {
        assert!(ombi
            .may_ask(MEMBER)
            .await
            .is_ok_and(|holding| !holding.anything()));
    }
    assert!(paths(&http)
        .iter()
        .all(|path| path == "/api/v1/Identity/Users"));
}

#[tokio::test]
async fn an_account_without_roles_is_refused_rather_than_guessed_at() {
    let roleless = format!(r#"[{{"id":"{MEMBER}"}}]"#);
    let (ombi, _http, _kept) = scripted(vec![(200, roleless.as_str()); 3]);
    assert_eq!(
        refusal(ombi.may_ask(MEMBER).await),
        "Ombi's account holds no roles"
    );
    assert_eq!(
        refusal(ombi.hold_requests(MEMBER).await),
        "Ombi's account holds no roles"
    );
    assert_eq!(
        refusal(ombi.release_requests(MEMBER, Holding { taken: 1 }).await),
        "Ombi's account holds no roles"
    );
}

#[test]
fn a_period_ombi_files_under_reads_as_its_days_and_an_unknown_one_as_a_week() {
    assert_eq!(days_of(Some(&json!(2))), 30);
    assert_eq!(days_of(Some(&json!(9))), 7);
    assert_eq!(days_of(None), 7);
    assert_eq!(
        counted(
            &serde_json::Map::new(),
            "movieRequestQuota",
            "movieRequestLimitType"
        ),
        Left::default()
    );
}
