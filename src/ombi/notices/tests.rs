use lemonfiber_ports::service::{Failure, Noticing};
use serde_json::json;

use super::super::testing::{body, paths, scripted};

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

#[tokio::test]
async fn notices_are_shown_one_to_a_line_on_the_page_ombi_greets_with() {
    let landing = r#"{"enabled":false,"noticeEnabled":false,"noticeText":"","timeLimit":false}"#;
    let (ombi, http, _kept) = scripted(vec![
        (200, landing),
        (200, "true"),
        (200, landing),
        (200, "true"),
    ]);
    let notices = [
        "The disk is full: nothing new arrives until there is room.".to_owned(),
        "Films <b>& series</b> say \"soon\" and 'later'".to_owned(),
    ];
    assert!(ombi.set_notices(&notices).await.is_ok());
    assert_eq!(
        body(&http, 1),
        json!({
            "enabled": true,
            "noticeEnabled": true,
            "noticeText": "The disk is full: nothing new arrives until there is room.<br>Films &lt;b&gt;&amp; series&lt;/b&gt; say &quot;soon&quot; and &#39;later&#39;",
            "timeLimit": false,
        })
    );
    assert!(ombi.set_notices(&[]).await.is_ok());
    assert_eq!(
        body(&http, 3),
        json!({"enabled": false, "noticeEnabled": false, "noticeText": "", "timeLimit": false})
    );
    assert_eq!(
        paths(&http).first().map(String::as_str),
        Some("/api/v1/Settings/landingpage")
    );
}

#[tokio::test]
async fn a_notice_breaking_a_line_or_a_page_not_in_its_shape_is_refused() {
    let (ombi, http, _kept) = scripted(vec![(200, "[]")]);
    assert_eq!(
        refusal(ombi.set_notices(&["one\nand another".to_owned()]).await),
        "Ombi shows one notice to a line, so a notice may not break a line itself"
    );
    assert!(http.requests().is_empty());
    assert_eq!(
        refusal(ombi.set_notices(&["one".to_owned()]).await),
        "the page Ombi greets everybody with is not in the shape expected"
    );
}
