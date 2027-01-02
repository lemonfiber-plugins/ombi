//! A request Ombi saved and never sent to the curator that fetches it: found again after an
//! ask that came to nothing clear, or that met it as already requested, and sent on by Ombi
//! itself in the name it was made in.
//!
//! Ombi dates a film's approval just before it sends the film on, so an approved film whose
//! approval holds no date was never sent. It dates no approval of a series it approved as
//! it was asked for, so the season requests whose sending failed are kept here by number.
//! What Ombi failed to send and will send again is in its own queue, and is left to it.

use lemonfiber_adapter_kit::shared::{Shared, SharedName};
use lemonfiber_ports::http::{Method, Response};
use lemonfiber_ports::instant::Instant;
use lemonfiber_ports::media::Kind;
use lemonfiber_ports::service::{Asked, Failure, Wish};
use serde::Deserialize;
use serde_json::{json, Value};

use super::records::{films, series, Film, Seasons};
use super::{said_words, Ombi, TELEVISION};

/// The file the season requests Ombi saved and did not send are kept in.
const UNSENT: &str = "unsent-seasons.json";

/// The mode it is kept with: the adapter's alone.
const KEPT: u32 = 0o600;

/// What Ombi opens the date of an approval it never dated with.
const UNDATED: &str = "0001-01-01";

/// The codes Ombi refuses an ask with for what it already holds a request for.
const ALREADY_CODES: [&str; 2] = ["AlreadyRequested", "EpisodesAlreadyRequested"];

/// What Ombi opens the same refusal with for a series, which carries no code.
const ALREADY_WORDS: &str = "We already have episodes requested from series";

/// What Ombi says of a film its curator already holds and watches for.
const CURATOR_HOLDS_IT: &str = "Movie is already monitored";

/// The first status that says Ombi failed rather than refused.
const FAILED: u16 = 500;

/// An ask as it was made of Ombi.
pub(super) struct Ask<'a> {
    /// The member it was made for, or none for the adapter's own account.
    pub(super) member: Option<&'a str>,
    /// What was asked for.
    pub(super) wish: &'a Wish,
    /// The number Ombi knows the title by.
    pub(super) number: i64,
    /// When it was made.
    pub(super) at: Instant,
}

/// What Ombi's answer to an ask it named no request for says.
#[derive(Debug, PartialEq, Eq)]
enum Unfiled {
    /// That it failed, or nothing of why: a request may stand.
    Unclear,
    /// That it already holds a request for it.
    Already,
    /// That it refuses it.
    Refused,
}

/// Where a request Ombi holds stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Stands {
    /// It waits for approval.
    Waiting,
    /// It was approved, and is no film never sent.
    Approved,
    /// It is an approved film Ombi never began to send.
    Undated,
    /// It was denied, or what it asks for is here.
    Ended,
}

impl Stands {
    const fn of(approved: bool, ended: bool) -> Self {
        match (ended, approved) {
            (true, _) => Self::Ended,
            (false, true) => Self::Approved,
            (false, false) => Self::Waiting,
        }
    }
}

/// A request Ombi holds for the title asked for.
pub(super) struct Standing {
    kind: Kind,
    id: i64,
    stands: Stands,
    made: Option<Instant>,
    /// Whether the one asking made it.
    theirs: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Queued {
    #[serde(default)]
    request_id: i64,
    #[serde(rename = "type")]
    kind: u8,
}

impl Film {
    /// Whether Ombi approved this film and never began to send it.
    pub(super) fn never_sent(&self) -> bool {
        self.approved
            && !self.ended()
            && self
                .marked_as_approved
                .as_deref()
                .is_some_and(|date| date.starts_with(UNDATED))
    }

    fn standing(&self, member: Option<&str>) -> Standing {
        Standing {
            kind: Kind::Movies,
            id: self.id,
            stands: if self.never_sent() {
                Stands::Undated
            } else {
                Stands::of(self.approved, self.ended())
            },
            made: self.made(),
            theirs: self.asked_by(member),
        }
    }
}

impl Seasons {
    fn standing(&self, member: Option<&str>) -> Standing {
        Standing {
            kind: Kind::Tv,
            id: self.id,
            stands: Stands::of(self.approved, self.ended()),
            made: self.made(),
            theirs: self.asked_by(member),
        }
    }
}

impl Standing {
    fn asked(&self) -> Asked {
        Asked {
            request: match self.kind {
                Kind::Movies => self.id,
                Kind::Tv => self.id + TELEVISION,
            },
            waiting: self.stands == Stands::Waiting,
        }
    }

    /// The number Ombi files this kind of request under in its queue and its paths.
    const fn filed_as(&self) -> u8 {
        match self.kind {
            Kind::Tv => 0,
            Kind::Movies => 1,
        }
    }
}

impl Ombi {
    /// What `ask` came to where Ombi answered it with `response`, which names no request,
    /// and `failure` is what that answer amounts to by itself: the request Ombi saved and
    /// did not send is sent on, and `failure` stands where there is none.
    pub(super) async fn unfiled(
        &self,
        ask: &Ask<'_>,
        response: &Response,
        failure: Failure,
    ) -> Result<Asked, Failure> {
        match read(response) {
            Unfiled::Refused => Err(failure),
            Unfiled::Unclear => {
                let saved = self
                    .standing(ask)
                    .await
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|one| {
                        one.theirs
                            && one.stands != Stands::Ended
                            && (one.stands == Stands::Undated || one.made >= Some(ask.at))
                    })
                    .max_by_key(|one| one.id)
                    .ok_or(failure)?;
                if saved.stands != Stands::Waiting {
                    self.sent_on(&saved).await?;
                }
                Ok(saved.asked())
            }
            Unfiled::Already => {
                let sent = self.unsent_sent_on(ask).await?;
                sent.iter()
                    .find(|one| one.theirs)
                    .or_else(|| sent.first().filter(|_| ask.member.is_some()))
                    .map(Standing::asked)
                    .ok_or(failure)
            }
        }
    }

    /// Every request for what `ask` names that was approved and never sent, sent on, whoever
    /// made it, each in the name it was made in.
    pub(super) async fn unsent_sent_on(&self, ask: &Ask<'_>) -> Result<Vec<Standing>, Failure> {
        let unsent = self.unsent_seasons().await;
        if ask.wish.kind == Kind::Tv && unsent.is_empty() {
            return Ok(Vec::new());
        }
        let mut standing = self.standing(ask).await?;
        standing.retain(|one| match one.kind {
            Kind::Movies => one.stands == Stands::Undated,
            Kind::Tv => one.stands == Stands::Approved && unsent.contains(&one.id),
        });
        for one in &standing {
            self.sent_on(one).await?;
        }
        Ok(standing)
    }

    /// The seasons of the series `number` in an approved request Ombi never sent.
    pub(super) async fn seasons_unsent(&self, number: i64) -> Vec<u32> {
        let unsent = self.unsent_seasons().await;
        if unsent.is_empty() {
            return Vec::new();
        }
        series(self)
            .await
            .unwrap_or_default()
            .iter()
            .filter(|one| one.external_provider_id == number)
            .flat_map(|one| &one.child_requests)
            .filter(|one| one.approved && !one.ended() && unsent.contains(&one.id))
            .flat_map(Seasons::numbers)
            .collect()
    }

    /// Every request Ombi holds for what `ask` names, whoever made it.
    async fn standing(&self, ask: &Ask<'_>) -> Result<Vec<Standing>, Failure> {
        let wanted = &ask.wish.seasons;
        Ok(match ask.wish.kind {
            Kind::Movies => films(self)
                .await?
                .iter()
                .filter(|film| film.the_movie_db_id == ask.number)
                .map(|film| film.standing(ask.member))
                .collect(),
            Kind::Tv => series(self)
                .await?
                .iter()
                .filter(|one| one.external_provider_id == ask.number)
                .flat_map(|one| &one.child_requests)
                .filter(|one| {
                    wanted.is_empty() || one.numbers().any(|season| wanted.contains(&season))
                })
                .map(|one| one.standing(ask.member))
                .collect(),
        })
    }

    /// `one`, which is approved, sent on by Ombi, or left to the queue Ombi sends again
    /// from. Season requests are kept as unsent until Ombi took them.
    async fn sent_on(&self, one: &Standing) -> Result<(), Failure> {
        self.keep_unsent(one, true).await;
        if !self.queued(one).await? {
            let handed = self.handed(one).await;
            if matches!(handed, Err(Failure::Unavailable { .. })) {
                self.keep_unsent(one, false).await;
            }
            handed?;
        }
        self.keep_unsent(one, false).await;
        Ok(())
    }

    /// `one` handed to Ombi's own sender, which looks at what the curator holds before it
    /// adds anything. A film Ombi never began to send is sent by the call that dates its
    /// approval; any other by the call that only sends.
    async fn handed(&self, one: &Standing) -> Result<(), Failure> {
        let response = if one.stands == Stands::Undated {
            self.send(
                Method::Post,
                "/Request/movie/approve",
                Some(json!({ "id": one.id, "is4K": false }).to_string()),
            )
            .await?
        } else {
            self.send_v2(
                Method::Post,
                &format!("/Requests/reprocess/{}/{}/false", one.filed_as(), one.id),
                None,
            )
            .await?
        };
        let Err(why) = self.took(&response) else {
            return Ok(());
        };
        let said: Value = serde_json::from_str(&response.body).unwrap_or_default();
        if said_words(&said).contains(&CURATOR_HOLDS_IT) || self.queued(one).await? {
            return Ok(());
        }
        Err(why)
    }

    /// Whether Ombi holds `one` among what it failed to send and sends again by itself.
    async fn queued(&self, one: &Standing) -> Result<bool, Failure> {
        let queued: Vec<Queued> = self
            .read("/RequestRetry", "what Ombi sends again could not be read")
            .await?;
        Ok(queued
            .iter()
            .any(|held| held.request_id == one.id && held.kind == one.filed_as()))
    }

    /// The season requests kept as saved and not sent, none where none can be read.
    async fn unsent_seasons(&self) -> Vec<i64> {
        let written = async {
            let name = SharedName::new(UNSENT)?;
            Shared::at(&self.kept).read(&name).await
        };
        written
            .await
            .ok()
            .flatten()
            .and_then(|written| serde_json::from_slice(&written).ok())
            .unwrap_or_default()
    }

    /// `one` kept among the season requests not sent, or no longer, and a film as it is:
    /// Ombi dates a film's own approval. Where it cannot be written, the log says so.
    async fn keep_unsent(&self, one: &Standing, unsent: bool) {
        let held = self.unsent_seasons().await;
        if one.kind == Kind::Movies || held.contains(&one.id) == unsent {
            return;
        }
        let mut keeping: Vec<i64> = held.into_iter().filter(|id| *id != one.id).collect();
        keeping.extend(unsent.then_some(one.id));
        let written = async {
            let name = SharedName::new(UNSENT)?;
            Shared::at(&self.kept)
                .write(&name, json!(keeping).to_string().into_bytes(), KEPT)
                .await
        };
        if let Err(why) = written.await {
            eprintln!("ombi-adapter: which seasons Ombi did not send could not be kept: {why}");
        }
    }
}

/// What `response`, which names no request, says became of the ask.
fn read(response: &Response) -> Unfiled {
    if response.status >= FAILED {
        return Unfiled::Unclear;
    }
    if !response.is_success() {
        return Unfiled::Refused;
    }
    let said: Value = serde_json::from_str(&response.body).unwrap_or_default();
    let words = said_words(&said);
    let already = said
        .get("errorCode")
        .and_then(Value::as_str)
        .is_some_and(|code| ALREADY_CODES.contains(&code))
        || words.iter().any(|word| word.starts_with(ALREADY_WORDS));
    if already {
        Unfiled::Already
    } else if words.is_empty() || said.get("result") == Some(&Value::Bool(true)) {
        Unfiled::Unclear
    } else {
        Unfiled::Refused
    }
}

#[cfg(test)]
mod tests;
