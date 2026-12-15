//! The household's standing notices, shown on the page Ombi greets everybody with: one
//! notice to a line, the page switched on to carry them, and the notice taken down where
//! there are none.

use async_trait::async_trait;
use lemonfiber_ports::http::Method;
use lemonfiber_ports::service::{Failure, Noticing};
use serde_json::Value;

use super::Ombi;

const LANDING: &str = "/Settings/landingpage";

/// What Ombi puts between two lines of a notice it shows as markup.
const LINE: &str = "<br>";

#[async_trait]
impl Noticing for Ombi {
    async fn set_notices(&self, notices: &[String]) -> Result<(), Failure> {
        if notices.iter().any(|notice| notice.contains(['\n', '\r'])) {
            return Err(self.refused(
                "Ombi shows one notice to a line, so a notice may not break a line itself",
            ));
        }
        let mut landing: Value = self
            .read(
                LANDING,
                "the page Ombi greets everybody with could not be read",
            )
            .await?;
        let Some(fields) = landing.as_object_mut() else {
            return Err(
                self.refused("the page Ombi greets everybody with is not in the shape expected")
            );
        };
        let showing = !notices.is_empty();
        let text: Vec<String> = notices.iter().map(String::as_str).map(escaped).collect();
        fields.insert("noticeEnabled".to_owned(), Value::Bool(showing));
        fields.insert("noticeText".to_owned(), Value::String(text.join(LINE)));
        if showing {
            fields.insert("enabled".to_owned(), Value::Bool(true));
        }
        self.written(Method::Post, LANDING, &landing).await
    }
}

/// `notice` as markup that shows it as written.
fn escaped(notice: &str) -> String {
    notice
        .chars()
        .map(|letter| match letter {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&quot;".to_owned(),
            '\'' => "&#39;".to_owned(),
            other => other.to_string(),
        })
        .collect()
}

#[cfg(test)]
mod tests;
