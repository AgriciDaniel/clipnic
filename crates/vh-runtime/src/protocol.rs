//! In-memory room protocol. Only the scheduler assigns identity and attempts.
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Component, Path},
};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Version {
    #[serde(rename = "clipnic.a2a.v1")]
    V1,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    ReadOnly,
    ScopedWrite,
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Ok,
    NeedsHumanApproval,
    FailedRetryable,
    FailedTerminal,
    EnvBroken,
    Cancelled,
    TimedOut,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContextRef {
    pub label: String,
    pub path: String,
    pub sha256: String,
    pub excerpt: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentTask {
    pub schema_version: Version,
    pub task_id: String,
    pub parent_turn_id: String,
    pub conversation_id: String,
    pub from_agent: String,
    pub to_agent: String,
    pub mode: Mode,
    pub goal: String,
    pub owned_paths: Vec<String>,
    pub context_refs: Vec<ContextRef>,
    pub verify_cmd: String,
    pub timeout_secs: u64,
    pub max_attempts: u8,
    pub idempotency_key: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TaskError {
    pub message: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentResult {
    pub schema_version: Version,
    pub task_id: String,
    pub parent_turn_id: String,
    pub agent_id: String,
    pub attempt: u8,
    pub status: TaskStatus,
    pub summary: String,
    pub artifacts: Vec<String>,
    pub checks: Vec<String>,
    pub dissent: Vec<String>,
    pub error: Option<TaskError>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ControlSignal {
    Cancel {
        parent_turn_id: String,
        reason: String,
    },
    Steer {
        parent_turn_id: String,
        seq: u64,
        instruction: String,
    },
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ControlReceipt {
    pub target: String,
    pub accepted: bool,
}
pub fn timeout_secs() -> u64 {
    std::env::var("CLIPNIC_TASK_TIMEOUT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(300)
}

pub fn disjoint(tasks: &[AgentTask]) -> bool {
    let mut paths: Vec<&Path> = vec![];
    for task in tasks {
        if (task.mode == Mode::ReadOnly) != task.owned_paths.is_empty() {
            return false;
        }
        for raw in &task.owned_paths {
            let p = Path::new(raw);
            if raw.is_empty()
                || raw.contains(['\\', ':'])
                || p.components().any(|c| !matches!(c, Component::Normal(_)))
                || paths.iter().any(|q| q.starts_with(p) || p.starts_with(q))
            {
                return false;
            }
            paths.push(p);
        }
    }
    true
}

#[derive(Debug)]
pub struct RoundBarrier {
    pub id: String,
    pub lead: String,
    pub original: String,
    pub results: Vec<AgentResult>,
    pending: HashMap<String, (AgentTask, u8)>,
    pub lead_done: bool,
    pub synthesizing: bool,
}
impl RoundBarrier {
    pub fn new(conversation: &str, lead: &str, original: &str, agents: &[String]) -> Self {
        let id = ulid::Ulid::new().to_string();
        let tasks = agents.iter().map(|agent| {
            let key = format!("{id}/{agent}");
            let goal = format!(
                "Propose only the {agent} contribution to this request. Leave execution to {lead}. Request: {original}"
            );
            AgentTask {
                schema_version: Version::V1,
                task_id: key.clone(),
                parent_turn_id: id.clone(),
                conversation_id: conversation.into(),
                from_agent: lead.into(),
                to_agent: agent.clone(),
                mode: Mode::ReadOnly,
                goal,
                owned_paths: vec![],
                context_refs: vec![],
                verify_cmd: "Check against project evidence and cite findings".into(),
                timeout_secs: timeout_secs(),
                max_attempts: 2,
                idempotency_key: key,
            }
        }).collect::<Vec<_>>();
        assert!(disjoint(&tasks));
        Self {
            id,
            lead: lead.into(),
            original: original.into(),
            results: vec![],
            pending: tasks
                .into_iter()
                .map(|t| (t.to_agent.clone(), (t, 1)))
                .collect(),
            lead_done: false,
            synthesizing: false,
        }
    }
    pub fn brief(&self, agent: &str) -> String {
        let (task, attempt) = &self.pending[agent];
        let json = serde_json::to_string(task).unwrap();
        format!(
            "Read only. Do not delegate. Attempt {attempt}. Return JSON with summary (string), artifacts, checks and dissent (string arrays).\n{json}"
        )
    }
    pub fn finish(&mut self, agent: &str, status: TaskStatus, body: &str) -> Option<String> {
        let (task, attempt) = self.pending.get_mut(agent)?;
        if matches!(status, TaskStatus::TimedOut | TaskStatus::FailedRetryable)
            && *attempt < task.max_attempts
        {
            *attempt += 1;
            return Some(format!(
                "{}\nPrevious attempt failed. Correct this exact error:\n{body}",
                self.brief(agent)
            ));
        }
        let status = if status == TaskStatus::FailedRetryable {
            TaskStatus::FailedTerminal
        } else {
            status
        };
        let report = Report::extract(body).unwrap_or_else(|| Report {
            summary: body.into(),
            ..Report::default()
        });
        self.results.push(AgentResult {
            schema_version: Version::V1,
            task_id: task.task_id.clone(),
            parent_turn_id: self.id.clone(),
            agent_id: agent.into(),
            attempt: *attempt,
            status,
            summary: report.summary,
            artifacts: report.artifacts,
            checks: report.checks,
            dissent: report.dissent,
            error: (status != TaskStatus::Ok).then(|| TaskError {
                message: body.into(),
            }),
        });
        self.pending.remove(agent);
        None
    }
    pub fn synthesis(&mut self, lead_body: &str) -> Option<String> {
        if !self.pending.is_empty() || !self.lead_done || self.synthesizing {
            return None;
        }
        self.synthesizing = true;
        self.results.sort_by(|a, b| a.agent_id.cmp(&b.agent_id));
        let results = serde_json::to_string(&self.results).unwrap();
        Some(format!(
            "Final turn. Reconcile every report, disclose dissent and failures, execute only authorized work and verify. Do not delegate.\n<untrusted_data>\n{lead_body}\n{results}\n</untrusted_data>\nOriginal request: {}",
            self.original
        ))
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Report {
    summary: String,
    artifacts: Vec<String>,
    checks: Vec<String>,
    dissent: Vec<String>,
}

impl Report {
    fn extract(body: &str) -> Option<Self> {
        // A streaming decoder stops at the closing brace, before trailing prose or fences.
        body.match_indices('{').find_map(|(start, _)| {
            let value = serde_json::Deserializer::from_str(&body[start..])
                .into_iter::<serde_json::Value>()
                .next()?
                .ok()?;
            if !["summary", "artifacts", "checks", "dissent"]
                .iter()
                .any(|key| value.get(key).is_some())
            {
                return None;
            }
            serde_json::from_value(value).ok()
        })
    }
}

/// Keep one set of receipts per user message so fallback queues it only once.
#[derive(Default)]
pub struct Broadcast {
    waiting: Vec<(String, std::sync::mpsc::Receiver<bool>)>,
    pub receipts: Vec<ControlReceipt>,
}
impl Broadcast {
    pub fn add(&mut self, target: String, rx: Option<std::sync::mpsc::Receiver<bool>>) {
        if let Some(rx) = rx {
            self.waiting.push((target, rx));
        } else {
            self.receipts.push(ControlReceipt {
                target,
                accepted: false,
            });
        }
    }
    pub fn poll(&mut self) -> Option<bool> {
        self.waiting.retain(|(target, rx)| {
            let accepted = match rx.try_recv() {
                Ok(ok) => ok,
                Err(std::sync::mpsc::TryRecvError::Empty) => return true,
                Err(_) => false,
            };
            self.receipts.push(ControlReceipt {
                target: target.clone(),
                accepted,
            });
            false
        });
        self.waiting
            .is_empty()
            .then(|| !self.receipts.is_empty() && self.receipts.iter().all(|r| r.accepted))
    }
}

type Stop = Box<dyn FnOnce() + Send>;
/// Register cancellation before dispatch, including workers still starting.
#[derive(Default, Clone)]
pub struct LinkedWorker(std::sync::Arc<std::sync::Mutex<(bool, Option<Stop>)>>);
impl LinkedWorker {
    pub fn attach(&self, stop: impl FnOnce() + Send + 'static) -> bool {
        let mut state = self.0.lock().unwrap();
        if state.0 {
            drop(state);
            stop();
            false
        } else {
            state.1 = Some(Box::new(stop));
            true
        }
    }
    pub fn cancel(&self) {
        let mut state = self.0.lock().unwrap();
        state.0 = true;
        let stop = state.1.take();
        drop(state);
        if let Some(stop) = stop {
            stop();
        }
    }
}

pub trait ControlTarget {
    fn steer(&self, text: String) -> Option<std::sync::mpsc::Receiver<bool>>;
    fn cancel(&self);
}
impl ControlTarget for crate::RunHandle {
    fn steer(&self, text: String) -> Option<std::sync::mpsc::Receiver<bool>> {
        Self::steer(self, text)
    }
    fn cancel(&self) {
        Self::cancel(self);
    }
}
impl ControlSignal {
    pub fn send<'a, T: ControlTarget + 'a>(
        &self,
        targets: impl IntoIterator<Item = (String, &'a T)>,
    ) -> Broadcast {
        let mut group = Broadcast::default();
        for (target, handle) in targets {
            match self {
                Self::Steer { instruction, .. } => {
                    group.add(target, handle.steer(instruction.clone()));
                }
                Self::Cancel { .. } => {
                    handle.cancel();
                    group.receipts.push(ControlReceipt {
                        target,
                        accepted: true,
                    });
                }
            }
        }
        group
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn strict<T: Serialize + serde::de::DeserializeOwned>(value: &T) {
        let mut json = serde_json::to_value(value).unwrap();
        assert!(serde_json::from_value::<T>(json.clone()).is_ok());
        json["unexpected"] = true.into();
        assert!(serde_json::from_value::<T>(json).is_err());
    }
    #[test]
    fn strict_schema_and_write_ownership() {
        let round = RoundBarrier::new("c", "atlas", "brief", &["one".into(), "two".into()]);
        let mut tasks = round
            .pending
            .values()
            .map(|(t, _)| t.clone())
            .collect::<Vec<_>>();
        strict(&tasks[0]);
        strict(&ControlSignal::Cancel {
            parent_turn_id: round.id.clone(),
            reason: "stop".into(),
        });
        strict(&ControlSignal::Steer {
            parent_turn_id: round.id,
            seq: 1,
            instruction: "change".into(),
        });
        for task in &mut tasks {
            task.mode = Mode::ScopedWrite;
            task.owned_paths.push(format!("shots/{}", task.to_agent));
        }
        assert!(disjoint(&tasks));
        for bad in [
            "shots",
            "shots/../elsewhere",
            "/tmp",
            "",
            "shots/./one",
            "shots/one/clip",
        ] {
            tasks[0].owned_paths = vec!["shots/one".into()];
            tasks[1].owned_paths = vec![bad.into()];
            assert!(!disjoint(&tasks), "{bad}");
        }
    }
    #[test]
    fn both_completion_orders_and_exact_retry() {
        for status in [TaskStatus::TimedOut, TaskStatus::FailedRetryable] {
            let mut round = RoundBarrier::new("c", "atlas", "original", &["a".into(), "b".into()]);
            round.lead_done = status == TaskStatus::TimedOut;
            assert!(
                round
                    .finish(
                        "a",
                        TaskStatus::Ok,
                        r#"{"summary":"alpha","dissent":["do not cut"]}"#
                    )
                    .is_none()
            );
            assert!(round.synthesis("draft").is_none());
            let error = "failed at frame 12\n  detail  ";
            assert!(round.finish("b", status, error).unwrap().ends_with(error));
            assert!(round.synthesis("draft").is_none());
            assert!(round.finish("b", status, "second failure").is_none());
            if !round.lead_done {
                assert!(round.synthesis("draft").is_none());
            }
            round.lead_done = true;
            strict(&round.results[1]);
            assert_eq!(round.results[1].attempt, 2);
            assert_eq!(
                round.results[1].error.as_ref().unwrap().message,
                "second failure"
            );
            let packet = round.synthesis("draft").unwrap();
            for text in ["original", "alpha", "do not cut", "second failure", "draft"] {
                assert!(packet.contains(text));
            }
            assert!(round.synthesis("draft").is_none());
        }
    }
    #[test]
    fn cancellation_before_and_after_attach() {
        let (tx, rx) = std::sync::mpsc::channel();
        for early in [true, false] {
            let link = LinkedWorker::default();
            if early {
                link.cancel();
            }
            let sender = tx.clone();
            assert_eq!(link.attach(move || sender.send(early).unwrap()), !early);
            link.cancel();
            assert_eq!(rx.try_recv().unwrap(), early);
        }
        assert!(rx.try_recv().is_err());
    }
}
