//! What Ombi tells the household, through the templates of its mobile notification agent:
//! each occasion is one template switched on or off, and approvals the household's own
//! policy made are told or kept quiet by one setting of Ombi's own.

use std::collections::BTreeSet;

use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Failure, Occasion, Telling};
use serde_json::Value;

use super::{Ombi, OMBI_SETTINGS};

const MOBILE: &str = "/Settings/notifications/mobile";

const TEMPLATES: &str = "notificationTemplates";

const QUIET_ON_POLICY: &str = "doNotSendNotificationsForAutoApprove";

/// The template Ombi sends a test through, which is no occasion of the household's.
const TEST: u64 = 5;

/// Each occasion, by the number Ombi files the template it is told through under.
const OCCASIONS: [(Occasion, u64); 5] = [
    (Occasion::Received, 0),
    (Occasion::Approved, 3),
    (Occasion::Arrived, 2),
    (Occasion::Failed, 7),
    (Occasion::Declined, 6),
];

/// What Ombi tells the household about.
pub(super) async fn telling(ombi: &Ombi) -> Result<Telling, Failure> {
    let mobile: Value = ombi
        .read(MOBILE, "what Ombi tells the household could not be read")
        .await?;
    let settings: Value = ombi
        .read(OMBI_SETTINGS, "Ombi's settings could not be read")
        .await?;
    let mut occasions: BTreeSet<Occasion> = OCCASIONS
        .into_iter()
        .filter(|(_, filed)| templates(&mobile).any(|(number, on)| number == Some(*filed) && on))
        .map(|(occasion, _)| occasion)
        .collect();
    if settings.get(QUIET_ON_POLICY).and_then(Value::as_bool) != Some(true) {
        occasions.insert(Occasion::ApprovedByPolicy);
    }
    let others = templates(&mobile).any(|(number, on)| on && other(number));
    let enabled = templates(&mobile).any(|(_, on)| on);
    Ok(Telling {
        enabled,
        occasions,
        others,
    })
}

/// Tell the household on exactly `telling`'s occasions, and on Ombi's others where it
/// says so; nothing at all where it is switched off.
pub(super) async fn tell(ombi: &Ombi, telling: &Telling) -> Result<(), Failure> {
    let mut mobile: Value = ombi
        .read(MOBILE, "what Ombi tells the household could not be read")
        .await?;
    let Some(listed) = mobile.get_mut(TEMPLATES).and_then(Value::as_array_mut) else {
        return Err(ombi.refused("Ombi's mobile agent holds no templates"));
    };
    for template in listed.iter_mut() {
        let number = template.get("notificationType").and_then(Value::as_u64);
        let on = telling.enabled
            && OCCASIONS
                .into_iter()
                .find(|(_, filed)| Some(*filed) == number)
                .map_or_else(
                    || telling.others && other(number),
                    |(occasion, _)| telling.occasions.contains(&occasion),
                );
        if let Some(fields) = template.as_object_mut() {
            fields.insert("enabled".to_owned(), Value::Bool(on));
        }
    }
    ombi.written(Method::Post, MOBILE, &mobile).await?;
    let mut settings: Value = ombi
        .read(OMBI_SETTINGS, "Ombi's settings could not be read")
        .await?;
    let Some(fields) = settings.as_object_mut() else {
        return Err(ombi.refused("Ombi's settings are not in the shape expected"));
    };
    let quiet = !(telling.enabled && telling.occasions.contains(&Occasion::ApprovedByPolicy));
    fields.insert(QUIET_ON_POLICY.to_owned(), Value::Bool(quiet));
    ombi.written(Method::Post, OMBI_SETTINGS, &settings).await
}

/// Each template the mobile agent holds: the number it is filed under, and whether it is on.
fn templates(mobile: &Value) -> impl Iterator<Item = (Option<u64>, bool)> + '_ {
    mobile
        .get(TEMPLATES)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|template| {
            (
                template.get("notificationType").and_then(Value::as_u64),
                template.get("enabled").and_then(Value::as_bool) == Some(true),
            )
        })
}

/// Whether the template filed under `number` is one of Ombi's that no occasion names.
fn other(number: Option<u64>) -> bool {
    number.is_some_and(|number| {
        number != TEST && !OCCASIONS.into_iter().any(|(_, filed)| filed == number)
    })
}

#[cfg(test)]
mod tests;
