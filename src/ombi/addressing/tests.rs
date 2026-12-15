use lemonfiber_ports::service::{Addressing, Failure};

use super::super::testing::{paths, scripted};
use super::super::TELEVISION;

fn refusal<T: std::fmt::Debug>(outcome: Result<T, Failure>) -> String {
    match outcome {
        Err(Failure::Refused { detail, .. }) => detail,
        other => format!("{other:?}"),
    }
}

#[tokio::test]
async fn a_request_ombi_holds_reaches_nobody_of_their_own_and_one_it_does_not_is_refused() {
    let (ombi, http, _kept) = scripted(vec![
        (200, r#"[{"id":3}]"#),
        (200, r#"[{"childRequests":[{"id":7}]}]"#),
        (200, "[]"),
        (200, "[]"),
    ]);
    assert_eq!(ombi.reachable(3).await.ok(), Some(Vec::new()));
    assert_eq!(ombi.reachable(7 + TELEVISION).await.ok(), Some(Vec::new()));
    let missing = "Ombi holds no request by that number";
    assert_eq!(refusal(ombi.reachable(4).await), missing);
    assert_eq!(refusal(ombi.reachable(8 + TELEVISION).await), missing);
    assert_eq!(refusal(ombi.reachable(0).await), missing);
    assert_eq!(
        paths(&http),
        [
            "/api/v1/Request/movie",
            "/api/v1/Request/tv",
            "/api/v1/Request/movie",
            "/api/v1/Request/tv"
        ]
    );
}
