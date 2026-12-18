//! Data behind the Final Check sheet: the checker's verdict from `work/check.json` and the
//! count of things that need the person (pending approvals, open questions, a "revise").

use std::path::Path;
use vh_core::ApprovalDecision;
use vh_ledger::{AgentQuestionRecord, ApprovalRecord};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckOutcome {
    Ship,
    Revise,
    Blocked,
}

/// What the final check run wrote (`work/check.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckVerdict {
    pub outcome: CheckOutcome,
    pub summary: String,
    /// `(shot_id, fix)` for each shot the checker wants redone.
    pub fixes: Vec<(String, String)>,
}

impl CheckVerdict {
    pub fn parse(text: &str) -> Option<Self> {
        let v: serde_json::Value = serde_json::from_str(text).ok()?;
        let verdict = v.get("verdict")?.as_str()?.trim().to_ascii_lowercase();
        let outcome = match verdict.as_str() {
            "ship" => CheckOutcome::Ship,
            "revise" => CheckOutcome::Revise,
            "blocked" => CheckOutcome::Blocked,
            _ => return None,
        };
        let summary = v
            .get("summary")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_owned();
        let fixes = v
            .get("shots")
            .and_then(serde_json::Value::as_array)
            .map(|shots| {
                shots
                    .iter()
                    .filter_map(|s| {
                        let id = s.get("shot_id")?.as_str()?.trim().to_owned();
                        let fix = s
                            .get("fix")
                            .and_then(serde_json::Value::as_str)
                            .unwrap_or_default()
                            .trim()
                            .to_owned();
                        (!id.is_empty()).then_some((id, fix))
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Self {
            outcome,
            summary,
            fixes,
        })
    }

    /// Reads `<project>/work/check.json`. Refuses symlinks and files over 1 MB. Runs on a
    /// worker thread, never during render.
    pub fn read(project_dir: &Path) -> Option<Self> {
        let path = project_dir.join("work").join("check.json");
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || meta.len() > 1024 * 1024 {
            return None;
        }
        Self::parse(&std::fs::read_to_string(&path).ok()?)
    }
}

pub fn pending_approvals(approvals: &[ApprovalRecord]) -> usize {
    approvals
        .iter()
        .filter(|a| a.human_decision == ApprovalDecision::Pending)
        .count()
}

pub fn open_questions(questions: &[AgentQuestionRecord]) -> usize {
    questions.iter().filter(|q| q.answer.is_none()).count()
}

/// How many things wait for the person: shown as the Final Check badge.
pub fn attention_count(
    approvals: &[ApprovalRecord],
    questions: &[AgentQuestionRecord],
    verdict: Option<&CheckVerdict>,
) -> usize {
    pending_approvals(approvals)
        + open_questions(questions)
        + usize::from(verdict.is_some_and(|v| v.outcome != CheckOutcome::Ship))
}

#[cfg(test)]
mod tests {
    use super::{CheckOutcome, CheckVerdict, attention_count};

    #[test]
    fn check_json_parses_ship_and_revise() {
        let ship = CheckVerdict::parse(r#"{"verdict":"ship","summary":"Clean.","shots":[]}"#)
            .expect("ship");
        assert_eq!(ship.outcome, CheckOutcome::Ship);
        assert_eq!(ship.summary, "Clean.");
        let revise = CheckVerdict::parse(
            r#"{"verdict":"revise","summary":"Two issues","shots":[{"shot_id":"shot-02","fix":"logo clipped"},{"shot_id":""}]}"#,
        )
        .expect("revise");
        assert_eq!(revise.outcome, CheckOutcome::Revise);
        let blocked = CheckVerdict::parse(r#"{"verdict":"blocked","summary":"missing"}"#).unwrap();
        assert_eq!(blocked.outcome, CheckOutcome::Blocked);
        assert_eq!(attention_count(&[], &[], Some(&blocked)), 1);
        assert_eq!(revise.fixes, vec![("shot-02".to_owned(), "logo clipped".to_owned())]);
        assert!(CheckVerdict::parse(r#"{"verdict":"maybe"}"#).is_none());
        assert!(CheckVerdict::parse("garbage").is_none());
        assert_eq!(attention_count(&[], &[], Some(&revise)), 1);
        assert_eq!(attention_count(&[], &[], Some(&ship)), 0);
    }

    #[test]
    fn check_json_is_read_from_work_and_symlinks_are_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        std::fs::create_dir_all(dir.path().join("work")).expect("work");
        assert!(CheckVerdict::read(dir.path()).is_none());
        std::fs::write(
            dir.path().join("work/check.json"),
            r#"{"verdict":"revise","summary":"x","shots":[]}"#,
        )
        .expect("write");
        assert!(CheckVerdict::read(dir.path()).is_some_and(|v| v.outcome != CheckOutcome::Ship));
        #[cfg(unix)]
        {
            let other = tempfile::tempdir().expect("other");
            std::fs::create_dir_all(other.path().join("work")).expect("work");
            std::os::unix::fs::symlink(
                dir.path().join("work/check.json"),
                other.path().join("work/check.json"),
            )
            .expect("symlink");
            assert!(CheckVerdict::read(other.path()).is_none());
        }
    }
}
