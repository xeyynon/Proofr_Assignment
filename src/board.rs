//! Lane A: tracking dashboard (kanban board, timeline). Owned by one builder.
//! The board itself is rendered by `/track` (templates/track.html); this module holds the
//! timeline model that both the board cards and the profile drawer show.

use crate::web::Shared;
use axum::Router;

pub fn routes() -> Router<Shared> {
    Router::new()
}

/// One step on a founder's outreach timeline.
pub struct Step {
    /// The word shown: a stage name ("Sent") or what happened ("Follow-up drafted").
    pub word: String,
    /// As stored: "YYYY-MM-DD HH:MM UTC". Empty for the upcoming follow-up.
    pub at: String,
    /// Machine-readable form of `at` for `<time datetime>`, e.g. "2026-12-07T08:55Z".
    pub iso: String,
    /// The follow-up date (YYYY-MM-DD) on the upcoming step; empty otherwise.
    pub date: String,
    /// "done" (filled dot with check), "current" (ring) or "next" (dashed ring).
    pub kind: &'static str,
}

/// Builds the timeline from `store.events()` (newest first, as the store returns them), the
/// founder's current stage and follow-up date. The newest "Stage: X" event that matches the
/// current stage is the current step; every other event is done. A follow-up step is added
/// only while the founder is Sent: after a reply the old follow-up date no longer applies.
pub fn timeline(events: &[(String, String)], stage: &str, follow_up: &str) -> Vec<Step> {
    let chrono: Vec<&(String, String)> = events.iter().rev().collect();
    let tag = format!("Stage: {stage}");
    let current = if stage.is_empty() { None } else { chrono.iter().rposition(|(w, _)| *w == tag) };
    let mut steps: Vec<Step> = chrono
        .iter()
        .enumerate()
        .map(|(i, (w, at))| Step {
            word: w.strip_prefix("Stage: ").unwrap_or(w).to_string(),
            at: at.clone(),
            iso: iso(at),
            date: String::new(),
            kind: if Some(i) == current { "current" } else { "done" },
        })
        .collect();
    if stage == "Sent" && !follow_up.is_empty() {
        steps.push(Step { word: "Follow-up due".to_string(), at: String::new(), iso: String::new(), date: follow_up.to_string(), kind: "next" });
    }
    steps
}

/// The newest step that already happened, for the card's "last event" line.
pub fn last(steps: &[Step]) -> Option<&Step> {
    steps.iter().rev().find(|s| s.kind != "next")
}

/// What an empty column says will fill it.
pub fn empty_text(stage: &str) -> String {
    if stage == "Drafted" {
        "Founders you draft an email for appear here.".to_string()
    } else {
        format!("Founders you mark {stage} appear here.")
    }
}

fn iso(at: &str) -> String {
    match at.strip_suffix(" UTC") {
        Some(t) if t.len() == 16 => format!("{}T{}Z", &t[..10], &t[11..]),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(w: &str, at: &str) -> (String, String) {
        (w.to_string(), at.to_string())
    }

    #[test]
    fn timeline_orders_oldest_first_and_marks_current() {
        // store.events() returns newest first.
        let events = vec![
            ev("Call prep sheet opened", "2026-12-07 10:00 UTC"),
            ev("Stage: Sent", "2026-12-07 09:00 UTC"),
            ev("Stage: Drafted", "2026-12-07 08:00 UTC"),
        ];
        let t = timeline(&events, "Sent", "2026-12-14");
        let words: Vec<&str> = t.iter().map(|s| s.word.as_str()).collect();
        assert_eq!(words, ["Drafted", "Sent", "Call prep sheet opened", "Follow-up due"]);
        assert_eq!(t[3].date, "2026-12-14");
        let kinds: Vec<&str> = t.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, ["done", "current", "done", "next"]);
        assert_eq!(t[0].iso, "2026-12-07T08:00Z");
        assert_eq!(last(&t).map(|s| s.word.as_str()), Some("Call prep sheet opened"));
    }

    #[test]
    fn no_follow_up_step_after_a_reply() {
        let events = vec![ev("Stage: Replied", "2026-12-08 08:00 UTC"), ev("Stage: Sent", "2026-12-07 08:00 UTC")];
        let t = timeline(&events, "Replied", "2026-12-14");
        assert!(t.iter().all(|s| s.kind != "next"));
        assert_eq!(t.last().map(|s| s.kind), Some("current"));
    }

    #[test]
    fn moving_back_marks_the_newest_matching_stage() {
        let events = vec![
            ev("Stage: Sent", "2026-12-09 08:00 UTC"),
            ev("Stage: Replied", "2026-12-08 08:00 UTC"),
            ev("Stage: Sent", "2026-12-07 08:00 UTC"),
        ];
        let t = timeline(&events, "Sent", "");
        let kinds: Vec<&str> = t.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, ["done", "done", "current"]);
    }
}
