use std::sync::mpsc;
use vh_runtime::protocol::{ControlSignal, ControlTarget};

#[derive(Default)]
struct Mock {
    inbox: std::cell::RefCell<Vec<String>>,
    accepted: bool,
}
impl ControlTarget for Mock {
    fn steer(&self, text: String) -> Option<mpsc::Receiver<bool>> {
        self.inbox.borrow_mut().push(text);
        let (tx, rx) = mpsc::channel();
        tx.send(self.accepted).unwrap();
        Some(rx)
    }
    fn cancel(&self) {
        self.inbox.borrow_mut().push("cancel".into());
    }
}
#[test]
fn controls_visit_every_target_and_keep_partial_receipts() {
    let targets = [
        Mock {
            accepted: true,
            ..Mock::default()
        },
        Mock::default(),
        Mock {
            accepted: true,
            ..Mock::default()
        },
    ];
    let members = || targets.iter().enumerate().map(|(i, t)| (i.to_string(), t));
    let mut steer = ControlSignal::Steer {
        parent_turn_id: "p".into(),
        seq: 1,
        instruction: "shorten".into(),
    }
    .send(members());
    assert_eq!(steer.poll(), Some(false));
    assert_eq!(
        steer
            .receipts
            .iter()
            .map(|r| r.accepted)
            .collect::<Vec<_>>(),
        [true, false, true]
    );
    let mut stop = ControlSignal::Cancel {
        parent_turn_id: "p".into(),
        reason: "stop".into(),
    }
    .send(members());
    assert_eq!(stop.poll(), Some(true));
    for t in targets {
        assert_eq!(t.inbox.into_inner(), ["shorten", "cancel"]);
    }
}
#[test]
fn sequential_context_keeps_original_and_late_dissent() {
    let body = format!("Original request\n{}\nSibling dissent", "x".repeat(3200));
    assert!(vh_runtime::build_handoff_context("A", &body, "B").contains(&body));
}

#[test]
fn council_reports() {
    use vh_runtime::protocol::{RoundBarrier, TaskStatus};
    let mut r = RoundBarrier::new("c", "lead", "request", &["a".into(), "b".into()]);
    r.lead_done = true;
    r.finish(
        "b",
        TaskStatus::Ok,
        r#"Here is my report:
```json
{"summary":"b","artifacts":["file"],"extra":1}
```"#,
    );
    r.finish(
        "a",
        TaskStatus::Ok,
        r#"Done: {"summary":"a","checks":["test"],"dissent":["wait"]} thanks"#,
    );
    let packet = r.synthesis("").unwrap();
    assert!(packet.find(r#""agent_id":"a""#).unwrap() < packet.find(r#""agent_id":"b""#).unwrap());
    for s in [
        r#""artifacts":["file"]"#,
        r#""checks":["test"]"#,
        r#""dissent":["wait"]"#,
    ] {
        assert!(packet.contains(s), "{packet}");
    }
}
