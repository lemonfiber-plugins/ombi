use std::collections::BTreeSet;

use lemonfiber_ports::service::{Failure, Occasion, Requests, Telling};
use serde_json::{json, Value};

use super::super::testing::{body, paths, scripted};

fn mobile(on: &[u64]) -> String {
    let templates: Vec<Value> = [0, 1, 2, 3, 5, 6, 7, 8]
        .into_iter()
        .map(|number| json!({"id": number + 10, "notificationType": number, "agent": 4, "enabled": on.contains(&number)}))
        .collect();
    json!({"notificationTemplates": templates}).to_string()
}

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

#[tokio::test]
async fn what_ombi_tells_is_each_template_of_its_mobile_agent_and_its_quiet_on_policy() {
    let (ombi, http, _kept) = scripted(vec![
        (200, mobile(&[2, 3, 8]).as_str()),
        (200, r#"{"doNotSendNotificationsForAutoApprove":false}"#),
        (200, mobile(&[5]).as_str()),
        (200, r#"{"doNotSendNotificationsForAutoApprove":true}"#),
    ]);
    assert_eq!(
        Requests::telling(&ombi).await.ok(),
        Some(Telling {
            enabled: true,
            occasions: BTreeSet::from([
                Occasion::Arrived,
                Occasion::Approved,
                Occasion::ApprovedByPolicy
            ]),
            others: true,
        })
    );
    assert_eq!(
        Requests::telling(&ombi).await.ok(),
        Some(Telling {
            enabled: true,
            occasions: BTreeSet::new(),
            others: false
        })
    );
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Settings/notifications/mobile",
            "/api/v1/Settings/ombi",
            "/api/v1/Settings/notifications/mobile",
            "/api/v1/Settings/ombi",
        ]
    );
}

#[tokio::test]
async fn telling_switches_each_template_and_ombis_quiet_on_policy() {
    let (ombi, http, _kept) = scripted(vec![
        (200, mobile(&[]).as_str()),
        (200, "true"),
        (
            200,
            r#"{"apiKey":"kept","doNotSendNotificationsForAutoApprove":true}"#,
        ),
        (200, "true"),
        (200, mobile(&[0, 1, 2]).as_str()),
        (200, "true"),
        (200, r#"{"doNotSendNotificationsForAutoApprove":false}"#),
        (200, "true"),
    ]);
    let every = Telling {
        enabled: true,
        occasions: Occasion::ALL.into(),
        others: false,
    };
    assert!(Requests::tell(&ombi, &every).await.is_ok());
    let on: Vec<(u64, bool)> = body(&http, 1)
        .get("notificationTemplates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|one| {
            Some((
                one.get("notificationType")?.as_u64()?,
                one.get("enabled")?.as_bool()?,
            ))
        })
        .collect();
    assert_eq!(
        on,
        [
            (0, true),
            (1, false),
            (2, true),
            (3, true),
            (5, false),
            (6, true),
            (7, true),
            (8, false)
        ]
    );
    assert_eq!(
        body(&http, 3),
        json!({"apiKey": "kept", "doNotSendNotificationsForAutoApprove": false})
    );
    let silent = Telling {
        enabled: false,
        occasions: Occasion::ALL.into(),
        others: true,
    };
    assert!(Requests::tell(&ombi, &silent).await.is_ok());
    let none_on = body(&http, 5)
        .get("notificationTemplates")
        .and_then(Value::as_array)
        .is_some_and(|all| {
            all.iter()
                .all(|one| one.get("enabled") == Some(&json!(false)))
        });
    assert!(none_on);
    assert_eq!(
        body(&http, 7),
        json!({"doNotSendNotificationsForAutoApprove": true})
    );
}

#[tokio::test]
async fn others_are_ombis_templates_no_occasion_names_and_never_its_test() {
    let (ombi, http, _kept) = scripted(vec![
        (200, mobile(&[]).as_str()),
        (200, "true"),
        (200, "{}"),
        (200, "true"),
    ]);
    let others = Telling {
        enabled: true,
        occasions: BTreeSet::new(),
        others: true,
    };
    assert!(Requests::tell(&ombi, &others).await.is_ok());
    let on: Vec<u64> = body(&http, 1)
        .get("notificationTemplates")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|one| one.get("enabled") == Some(&json!(true)))
        .filter_map(|one| one.get("notificationType").and_then(Value::as_u64))
        .collect();
    assert_eq!(on, [1, 8]);
}

#[tokio::test]
async fn settings_not_in_the_shape_ombi_writes_are_refused() {
    let (ombi, _http, _kept) = scripted(vec![
        (200, "{}"),
        (200, mobile(&[]).as_str()),
        (200, "true"),
        (200, "[]"),
    ]);
    let telling = Telling {
        enabled: true,
        occasions: BTreeSet::new(),
        others: false,
    };
    assert_eq!(
        refusal(Requests::tell(&ombi, &telling).await),
        "Ombi's mobile agent holds no templates"
    );
    assert_eq!(
        refusal(Requests::tell(&ombi, &telling).await),
        "Ombi's settings are not in the shape expected"
    );
}
