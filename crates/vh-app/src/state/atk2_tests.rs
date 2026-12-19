// Attack lane atk2: headless GPUI attacks for Steering, Model Picker, GPU Cleanup, and Sidebar.
// Failing tests expose real user-facing bugs and are intentionally left failing.

use crate::defaults::StudioDefaults;
use crate::state::Delivery;
use crate::views::project_actions::delete_dialog_copy;
use crate::views::settings::{effective_defaults, supported_efforts};
use vh_core::{AgentId, EngineKind, ExecutionMode, MessageRole, ReasoningEffort};
use vh_ledger::{Ledger, MessageStatus};
use vh_runtime::StreamEvent;

fn colored_frame(tick: u64, width: u32, height: u32) -> Arc<RenderImage> {
    let mut bgra = Vec::with_capacity((width * height * 4) as usize);
    for y in 0..height {
        for x in 0..width {
            // Distinct quadrant pattern so zooming/panning/re-uploading is unmistakably visible.
            let (b, g, r) = match (x < width / 2, y < height / 2) {
                (true, true) => (20u8, 40u8, 230u8),
                (false, true) => (220u8, 60u8, 30u8),
                (true, false) => (40u8, 220u8, 40u8),
                (false, false) => (30u8, 210u8, 230u8),
            };
            bgra.extend_from_slice(&[b, g, r, 255]);
        }
    }
    crate::jobs::decode_bgra_to_render_image(vh_media::RawBgraFrame {
        width,
        height,
        pts_ms: tick * 40,
        bgra,
    })
    .unwrap()
}

fn update_app<R>(
    cx: &mut HeadlessAppContext,
    handle: AnyWindowHandle,
    view: &Entity<StudioApp>,
    f: impl FnOnce(&mut StudioApp, &mut Window, &mut Context<StudioApp>) -> R,
) -> R {
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, cx| {
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(app, w, cx)))
        })
    })
    .unwrap()
    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
}

fn finished_ok() -> StreamEvent {
    StreamEvent::Finished {
        ok: true,
        exit_code: 0,
        duration_ms: 25,
        error: None,
    }
}

fn finished_err(msg: &str) -> StreamEvent {
    StreamEvent::Finished {
        ok: false,
        exit_code: 1,
        duration_ms: 25,
        error: Some(msg.to_owned()),
    }
}

// =========================================================================
// 1. STEERING ATTACKS
// =========================================================================

#[core::prelude::v1::test]
fn atk2_steer_after_run_ended_before_ui_tick_queues_once() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        let (_, conv) = a.seed_idea_project_for_render("Steer end race").unwrap();
        a.sync_studio_draft(w, cx);
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("Initial turn", w, cx));
        a.submit_docked_studio_chat(w, cx);
        let run_id = a.conv_active_run[&conv.id];
        let (tx, rx) = std::sync::mpsc::channel();
        a.active_runs.get_mut(&run_id).unwrap().handle.rx = rx;
        // Engine finishes and sends Finished, but UI has not ticked yet.
        // Mock handle has no live stdin writer, matching a writer that already closed on EOF.
        tx.send(finished_ok()).unwrap();

        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("Late steer message", w, cx));
        a.submit_docked_studio_chat_as(Delivery::Steer, w, cx);
        assert_eq!(a.queued_messages[&conv.id].len(), 1);

        // UI ticks: old run completes and queued message dispatches ONCE.
        a.tick_background();
        assert!(!a.queued_messages.contains_key(&conv.id));
        assert!(a.active_run_for_conv(&conv.id).is_some());
        let new_run = a.conv_active_run[&conv.id];
        assert_ne!(new_run, run_id);

        let ledger = Ledger::open(&a.vault.ledger_path()).unwrap();
        let user_hits = ledger
            .list_messages(&conv.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == MessageRole::User && m.body == "Late steer message")
            .count();
        assert_eq!(user_hits, 1, "message must not vanish or double-send");
        a.stop_run_for_conv(&conv.id);
    });
}

#[core::prelude::v1::test]
fn atk2_steer_rejected_on_run_end_must_not_strand_message_without_turn() {
    // Real user race: user hits Steer right as the running turn ends.
    // `run.handle.steer()` still accepts into the channel before `writer` closes
    // (or Codex rejects `turn/steer` because the turn just ended), so the receipt
    // resolves `false`. The run finishes and the chat becomes idle.
    // The user's message must not be stranded without starting a new turn.
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        let (_, conv) = a.seed_idea_project_for_render("Steer boundary").unwrap();
        a.sync_studio_draft(w, cx);
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("Start cut", w, cx));
        a.submit_docked_studio_chat(w, cx);
        let run_id = a.conv_active_run[&conv.id];
        let (tx, rx) = std::sync::mpsc::channel();
        a.active_runs.get_mut(&run_id).unwrap().handle.rx = rx;

        // Inject a rejected steer receipt (turn ended before engine accepted it).
        a.mock_steer_receipt(false);
        tx.send(finished_ok()).unwrap();

        let start = Instant::now();
        while a.steering.needs_poll() || a.active_runs.contains_key(&run_id) {
            assert!(start.elapsed() < Duration::from_secs(5));
            a.tick_background();
            std::thread::sleep(Duration::from_millis(5));
        }
        settle(a);

        // Either a new run was launched for the rejected steer, or it is queued to run.
        let launched_or_queued = a.active_run_for_conv(&conv.id).is_some()
            || a.queued_messages
                .get(&conv.id)
                .is_some_and(|q| !q.is_empty());
        assert!(
            launched_or_queued,
            "steer rejected at run end was stranded with no turn launched and nothing queued; messages={:?}",
            a.messages
                .iter()
                .map(|m| (&m.role, &m.status, &m.body))
                .collect::<Vec<_>>()
        );
        a.stop_run_for_conv(&conv.id);
    });
}

#[core::prelude::v1::test]
fn atk2_rapid_double_steer_ui_preserves_both_in_order() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        let (_, conv) = a.seed_idea_project_for_render("Double steer").unwrap();
        a.sync_studio_draft(w, cx);
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("Start", w, cx));
        a.submit_docked_studio_chat(w, cx);

        a.mock_steer_receipt(true);
        a.mock_steer_receipt(true);

        let start = Instant::now();
        while a.steering.needs_poll() {
            assert!(start.elapsed() < Duration::from_secs(5));
            a.tick_background();
            std::thread::sleep(Duration::from_millis(5));
        }
        settle(a);

        let steered_count = Ledger::open(&a.vault.ledger_path())
            .unwrap()
            .list_messages(&conv.id)
            .unwrap()
            .into_iter()
            .filter(|m| {
                m.role == MessageRole::User
                    && m.body == "Hold the title for two seconds"
                    && m.status == MessageStatus::Completed
            })
            .count();
        assert_eq!(steered_count, 2, "both rapid steers must persist cleanly");
        a.stop_run_for_conv(&conv.id);
    });
}

#[core::prelude::v1::test]
fn atk2_queue_order_across_project_switch() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        let (slug_a, conv_a) = a.seed_idea_project_for_render("Project Alpha").unwrap();
        let (slug_b, conv_b) = a.seed_idea_project_for_render("Project Beta").unwrap();

        // Select A and start a live run, then queue A1 and A2.
        a.open_studio_for_project(&slug_a, crate::state::FilmTab::Review);
        a.open_conversation(&conv_a.id, cx);
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("A0", w, cx));
        a.submit_docked_studio_chat(w, cx);
        let alpha_run = a.conv_active_run[&conv_a.id];
        let (tx_alpha, rx_alpha) = std::sync::mpsc::channel();
        a.active_runs.get_mut(&alpha_run).unwrap().handle.rx = rx_alpha;

        for msg in ["A1", "A2"] {
            a.docked_chat_input
                .update(cx, |s, cx| s.set_value(msg, w, cx));
            a.submit_docked_studio_chat_as(Delivery::Queue, w, cx);
        }

        // Switch to Project B, start a live run, queue B1 and B2.
        a.open_studio_for_project(&slug_b, crate::state::FilmTab::Review);
        a.open_conversation(&conv_b.id, cx);
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("B0", w, cx));
        a.submit_docked_studio_chat(w, cx);
        let beta_run = a.conv_active_run[&conv_b.id];
        let (tx_beta, rx_beta) = std::sync::mpsc::channel();
        a.active_runs.get_mut(&beta_run).unwrap().handle.rx = rx_beta;

        for msg in ["B1", "B2"] {
            a.docked_chat_input
                .update(cx, |s, cx| s.set_value(msg, w, cx));
            a.submit_docked_studio_chat_as(Delivery::Queue, w, cx);
        }

        // Switch back to A, queue A3, then switch back to B so A drains in background.
        a.open_studio_for_project(&slug_a, crate::state::FilmTab::Review);
        a.open_conversation(&conv_a.id, cx);
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("A3", w, cx));
        a.submit_docked_studio_chat_as(Delivery::Queue, w, cx);

        a.open_studio_for_project(&slug_b, crate::state::FilmTab::Review);
        a.open_conversation(&conv_b.id, cx);
        assert_eq!(a.selected_slug.as_ref(), Some(&slug_b));

        // Drain A0 -> A1 -> A2 -> A3 while viewing Project B.
        tx_alpha.send(finished_ok()).unwrap();
        a.tick_background();
        assert_eq!(a.queued_messages[&conv_a.id].len(), 2);
        assert_eq!(a.queued_messages[&conv_a.id][0].body, "A2");
        assert_eq!(a.queued_messages[&conv_a.id][1].body, "A3");
        assert_eq!(a.queued_messages[&conv_b.id].len(), 2);

        let run_a1 = a.conv_active_run[&conv_a.id];
        let (tx_a1, rx_a1) = std::sync::mpsc::channel();
        a.active_runs.get_mut(&run_a1).unwrap().handle.rx = rx_a1;
        tx_a1.send(finished_ok()).unwrap();
        a.tick_background();
        assert_eq!(a.queued_messages[&conv_a.id].len(), 1);
        assert_eq!(a.queued_messages[&conv_a.id][0].body, "A3");

        let run_a2 = a.conv_active_run[&conv_a.id];
        let (tx_a2, rx_a2) = std::sync::mpsc::channel();
        a.active_runs.get_mut(&run_a2).unwrap().handle.rx = rx_a2;
        tx_a2.send(finished_ok()).unwrap();
        a.tick_background();
        assert!(!a.queued_messages.contains_key(&conv_a.id));

        // Verify strict FIFO order in A's ledger and zero bleed into B's ledger.
        let ledger = Ledger::open(&a.vault.ledger_path()).unwrap();
        let a_users: Vec<String> = ledger
            .list_messages(&conv_a.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == MessageRole::User)
            .map(|m| m.body)
            .collect();
        let b_users: Vec<String> = ledger
            .list_messages(&conv_b.id)
            .unwrap()
            .into_iter()
            .filter(|m| m.role == MessageRole::User)
            .map(|m| m.body)
            .collect();
        let a_tail = &a_users[a_users.len() - 4..];
        assert_eq!(a_tail, ["A0", "A1", "A2", "A3"]);
        assert!(
            !b_users.iter().any(|b| b.starts_with('A')),
            "Project A queued messages bled into Project B: {b_users:?}"
        );

        // Drain B0 -> B1 -> B2 cleanly.
        tx_beta.send(finished_ok()).unwrap();
        a.tick_background();
        assert_eq!(a.queued_messages[&conv_b.id].len(), 1);
        assert_eq!(a.queued_messages[&conv_b.id][0].body, "B2");

        a.stop_run_for_conv(&conv_a.id);
        a.stop_run_for_conv(&conv_b.id);
    });
}

#[core::prelude::v1::test]
fn atk2_stop_and_send_while_helpers_running_clears_helpers_and_abandoned_steers() {
    let (dir, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
            .load_ai_team()
            .unwrap();
        let (slug_bg, conv_bg) = a.seed_idea_project_for_render("Background helper").unwrap();
        let (slug, conv) = a.seed_idea_project_for_render("Stop helpers").unwrap();

        // Occupy 1 helper slot in a background conversation so `conv` gets 2 helpers + 1 overflow.
        a.open_studio_for_project(&slug_bg, crate::state::FilmTab::Review);
        a.open_conversation(&conv_bg.id, cx);
        a.sync_studio_draft(w, cx);
        a.pick_studio_agent(Some(AgentId::new("secretary")));
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("@Nova @Dash hold one slot", w, cx));
        a.submit_docked_studio_chat(w, cx);
        assert_eq!(a.steering.helpers.len(), 1);

        a.open_studio_for_project(&slug, crate::state::FilmTab::Review);
        a.open_conversation(&conv.id, cx);
        a.sync_studio_draft(w, cx);
        a.pick_studio_agent(Some(AgentId::new("secretary")));
        a.docked_chat_input.update(cx, |s, cx| {
            s.set_value("@Nova @Dash @Echo @Milo audit the edit", w, cx);
        });
        a.submit_docked_studio_chat(w, cx);
        assert_eq!(a.steering.helpers.len(), 3);
        assert!(a.pending_team_queues.contains_key(&conv.id));

        // Queue a pending steer whose receipt has not yet resolved (simulates clicking
        // Stop and send while a steer is still in flight on the cancelled run).
        a.mock_steer_receipt(false);

        let old_ids: Vec<u64> = a
            .active_runs
            .iter()
            .filter_map(|(&id, r)| (r.conv_id == conv.id).then_some(id))
            .collect();
        assert_eq!(old_ids.len(), 3, "1 lead + 2 helpers in target conv");
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("Fresh replacement direction", w, cx));
        a.submit_docked_studio_chat_as(Delivery::Replace, w, cx);

        // All prior runs (lead + helpers) in `conv` must be gone and team queue cleared.
        for old in &old_ids {
            assert!(!a.active_runs.contains_key(old), "old run {old} still active");
            assert!(!a.steering.helpers.contains(old), "old helper {old} still tracked");
        }
        assert!(
            !a.pending_team_queues.contains_key(&conv.id),
            "old pending team queue must be cleared on Stop and send"
        );
        // Background conversation's helper must remain untouched!
        assert_eq!(a.steering.helpers.len(), 1);

        // Tick pending steer cleanup.
        let start = Instant::now();
        while a.steering.needs_poll() {
            assert!(start.elapsed() < Duration::from_secs(5));
            a.tick_background();
            std::thread::sleep(Duration::from_millis(5));
        }
        settle(a);

        // An abandoned steer from the cancelled run must NOT be appended AFTER the
        // replacement turn in the conversation transcript.
        let msgs = Ledger::open(&a.vault.ledger_path())
            .unwrap()
            .list_messages(&conv.id)
            .unwrap();
        let replace_idx = msgs
            .iter()
            .position(|m| m.body == "Fresh replacement direction")
            .expect("replacement message saved");
        let late_abandoned = msgs
            .iter()
            .skip(replace_idx + 1)
            .find(|m| m.body == "Hold the title for two seconds");
        assert!(
            late_abandoned.is_none(),
            "abandoned steer from stopped run was written AFTER the replacement turn: {late_abandoned:?}"
        );
        a.stop_run_for_conv(&conv.id);
        a.stop_run_for_conv(&conv_bg.id);
    });
}

#[core::prelude::v1::test]
fn atk2_helper_cap_and_simultaneous_finish_advances_queue_once() {
    let (dir, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
            .load_ai_team()
            .unwrap();
        let (slug_bg, conv_bg) = a.seed_idea_project_for_render("Slot holder").unwrap();
        let (slug, conv) = a.seed_idea_project_for_render("Helper cap").unwrap();

        // Hold 1 helper slot in conv_bg so global cap of 3 leaves 2 slots for conv,
        // forcing 1 specialist into conv's pending_team_queues.
        a.open_studio_for_project(&slug_bg, crate::state::FilmTab::Review);
        a.open_conversation(&conv_bg.id, cx);
        a.sync_studio_draft(w, cx);
        a.pick_studio_agent(Some(AgentId::new("secretary")));
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("@Nova @Dash hold slot", w, cx));
        a.submit_docked_studio_chat(w, cx);
        assert_eq!(a.steering.helpers.len(), 1);

        a.open_studio_for_project(&slug, crate::state::FilmTab::Review);
        a.open_conversation(&conv.id, cx);
        a.sync_studio_draft(w, cx);
        a.pick_studio_agent(Some(AgentId::new("secretary")));
        a.docked_chat_input.update(cx, |s, cx| {
            s.set_value("@Nova @Dash @Echo @Milo review all", w, cx);
        });
        a.submit_docked_studio_chat(w, cx);
        assert_eq!(a.steering.helpers.len(), 3, "global helper cap enforced at 3");
        let conv_runs: Vec<u64> = a
            .active_runs
            .iter()
            .filter_map(|(&id, r)| (r.conv_id == conv.id).then_some(id))
            .collect();
        assert_eq!(conv_runs.len(), 3, "1 lead + 2 helpers in target conv");
        let queued_specialists = a.pending_team_queues[&conv.id].len();
        assert_eq!(
            queued_specialists, 1,
            "overflow specialist beyond global cap must wait in pending_team_queues"
        );

        // Queue a user follow-up too; it must wait until pending_team_queues finishes.
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("User follow up", w, cx));
        a.submit_docked_studio_chat_as(Delivery::Queue, w, cx);

        let mut senders = std::collections::HashMap::new();
        for &id in &conv_runs {
            let (tx, rx) = std::sync::mpsc::channel();
            a.active_runs.get_mut(&id).unwrap().handle.rx = rx;
            senders.insert(id, tx);
        }

        // Finish all 3 runs of `conv` simultaneously in a single tick.
        for (_, tx) in senders.drain() {
            tx.send(finished_ok()).unwrap();
        }
        a.tick_background();

        // Queue must advance by strictly ONE specialist, and user follow-up must still wait.
        let conv_runs_after = a
            .active_runs
            .values()
            .filter(|r| r.conv_id == conv.id)
            .count();
        assert_eq!(
            conv_runs_after, 1,
            "simultaneous completion must advance only 1 queued specialist"
        );
        assert!(
            !a.pending_team_queues.contains_key(&conv.id),
            "single overflow specialist should now be running"
        );
        assert_eq!(
            a.queued_messages[&conv.id].len(),
            1,
            "queued user message must wait until overflow specialist finishes"
        );
        a.stop_run_for_conv(&conv.id);
        a.stop_run_for_conv(&conv_bg.id);
    });
}

#[core::prelude::v1::test]
fn atk2_helper_crash_and_partial_disconnect_keeps_lead_and_marks_failure() {
    let (dir, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
            .load_ai_team()
            .unwrap();
        let (_, conv) = a.seed_idea_project_for_render("Helper crash").unwrap();
        a.sync_studio_draft(w, cx);
        a.pick_studio_agent(Some(AgentId::new("secretary")));
        a.docked_chat_input.update(cx, |s, cx| {
            s.set_value("@Nova @Dash @Echo @Milo check audio and motion", w, cx);
        });
        a.submit_docked_studio_chat(w, cx);
        assert_eq!(a.active_runs.len(), 4);

        let lead_id = a.conv_active_run[&conv.id];
        let mut helper_ids: Vec<u64> = a.steering.helpers.iter().copied().collect();
        helper_ids.sort_unstable();
        let mut senders = std::collections::HashMap::new();
        for run in a.active_runs.values_mut() {
            let (tx, rx) = std::sync::mpsc::channel();
            run.handle.rx = rx;
            senders.insert(run.run_id, tx);
        }

        // Helper 1 crashes cleanly with Finished { ok: false }.
        let h1 = helper_ids[0];
        let h1_msg = a.active_runs[&h1].message_id.clone();
        senders
            .remove(&h1)
            .unwrap()
            .send(finished_err("helper crash"))
            .unwrap();
        a.tick_background();
        assert!(a.active_runs.contains_key(&lead_id), "lead must stay alive");
        assert!(!a.steering.helpers.contains(&h1));
        assert!(
            a.steering.failures.contains(&h1_msg),
            "clean helper failure must be tracked in steering.failures"
        );

        // Helper 2 emits partial text then its worker dies abruptly (channel disconnects
        // without a Finished event, e.g. SIGKILL/OOM).
        let h2 = helper_ids[1];
        let h2_msg = a.active_runs[&h2].message_id.clone();
        let tx_h2 = senders.remove(&h2).unwrap();
        tx_h2
            .send(StreamEvent::TextDelta("Halfway through checking...".into()))
            .unwrap();
        drop(tx_h2);
        a.tick_background();
        assert!(a.active_runs.contains_key(&lead_id), "lead must stay alive");
        assert!(!a.steering.helpers.contains(&h2));
        assert!(
            a.steering.failures.contains(&h2_msg),
            "helper that crashed/disconnected after partial output must also be flagged in steering.failures"
        );
        a.stop_run_for_conv(&conv.id);
    });
}

#[core::prelude::v1::test]
fn atk2_lead_crash_while_helper_runs_must_not_handoff_to_next_specialist() {
    // If Nova (lead) crashes while a parallel helper is still running, and overflow
    // specialists are waiting in pending_team_queues, finishing the helper must NOT
    // hand off to the next specialist with a failed/empty lead response.
    let (dir, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
            .load_ai_team()
            .unwrap();
        let (slug_bg, conv_bg) = a.seed_idea_project_for_render("Slot holder 2").unwrap();
        let (slug, conv) = a.seed_idea_project_for_render("Lead crash").unwrap();

        // Hold 1 helper slot so `conv` has 2 helpers + 1 overflow in pending_team_queues.
        a.open_studio_for_project(&slug_bg, crate::state::FilmTab::Review);
        a.open_conversation(&conv_bg.id, cx);
        a.sync_studio_draft(w, cx);
        a.pick_studio_agent(Some(AgentId::new("secretary")));
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("@Nova @Dash hold slot", w, cx));
        a.submit_docked_studio_chat(w, cx);

        a.open_studio_for_project(&slug, crate::state::FilmTab::Review);
        a.open_conversation(&conv.id, cx);
        a.sync_studio_draft(w, cx);
        a.pick_studio_agent(Some(AgentId::new("secretary")));
        a.docked_chat_input.update(cx, |s, cx| {
            s.set_value("@Nova @Dash @Echo @Milo full review", w, cx);
        });
        a.submit_docked_studio_chat(w, cx);
        assert!(a.pending_team_queues.contains_key(&conv.id));

        let lead_id = a.conv_active_run[&conv.id];
        let conv_runs: Vec<u64> = a
            .active_runs
            .iter()
            .filter_map(|(&id, r)| (r.conv_id == conv.id).then_some(id))
            .collect();
        let mut senders = std::collections::HashMap::new();
        for id in conv_runs {
            let (tx, rx) = std::sync::mpsc::channel();
            a.active_runs.get_mut(&id).unwrap().handle.rx = rx;
            senders.insert(id, tx);
        }

        // Lead crashes FIRST while helpers are still running.
        senders
            .remove(&lead_id)
            .unwrap()
            .send(finished_err("lead crashed"))
            .unwrap();
        a.tick_background();

        // Active helpers for this conversation must be cancelled immediately on lead crash.
        for (_, tx) in senders.drain() {
            assert!(
                tx.send(finished_ok()).is_err(),
                "helper channel should be dropped when lead crashes mid-round"
            );
        }
        a.tick_background();

        let conv_active: Vec<&str> = a
            .active_runs
            .values()
            .filter(|r| r.conv_id == conv.id)
            .map(|r| r.agent_id.as_str())
            .collect();
        assert!(
            conv_active.is_empty(),
            "after lead crashed, overflow team handoff should not launch: active_runs={conv_active:?}"
        );
        a.stop_run_for_conv(&conv.id);
        a.stop_run_for_conv(&conv_bg.id);
    });
}

#[core::prelude::v1::test]
fn atk2_agy_fallback_note_and_queue_dispatch() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        let (_, conv) = a.seed_idea_project_for_render("Agy note").unwrap();
        a.sync_studio_draft(w, cx);
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("First agy turn", w, cx));
        a.submit_docked_studio_chat(w, cx);
        let run_id = a.conv_active_run[&conv.id];
        let (tx, rx) = std::sync::mpsc::channel();
        {
            let run = a.active_runs.get_mut(&run_id).unwrap();
            run.engine = EngineKind::Agy;
            run.handle.rx = rx;
        }
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("Agy steer attempt", w, cx));
        a.submit_docked_studio_chat_as(Delivery::Steer, w, cx);
        assert_eq!(
            a.status_notice.as_deref(),
            Some("Antigravity takes this after the current step")
        );
        assert_eq!(a.queued_messages[&conv.id].len(), 1);
        tx.send(finished_ok()).unwrap();
        a.tick_background();
        assert!(!a.queued_messages.contains_key(&conv.id));
        assert!(a.active_run_for_conv(&conv.id).is_some());
        a.stop_run_for_conv(&conv.id);
    });
}

// =========================================================================
// 2. MODEL PICKER ATTACKS
// =========================================================================

#[core::prelude::v1::test]
fn atk2_provider_switch_mid_run_blocked_in_chat_and_studio() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        let (_, conv) = a.seed_idea_project_for_render("Mid-run switch").unwrap();
        let orig_engine = conv.engine;
        let orig_model = conv.model.clone();
        let orig_effort = conv.reasoning_effort;

        // Seed a session so we can confirm provider switch does not wipe sessions mid-run.
        Ledger::open(&a.vault.ledger_path())
            .unwrap()
            .upsert_conversation_session(
                &conv.id,
                &AgentId::new("secretary"),
                orig_engine,
                "sess-keep",
            )
            .unwrap();

        a.sync_studio_draft(w, cx);
        a.docked_chat_input
            .update(cx, |s, cx| s.set_value("Working", w, cx));
        a.submit_docked_studio_chat(w, cx);
        assert!(a.active_run_for_conv(&conv.id).is_some());

        // Attempt to switch provider mid-run.
        let other = if orig_engine == EngineKind::Claude {
            EngineKind::Codex
        } else {
            EngineKind::Claude
        };
        let next = effective_defaults(StudioDefaults {
            engine: other,
            model: crate::defaults::default_model_for(other),
            effort: ReasoningEffort::High,
            ..Default::default()
        });
        a.select_chat_model(&conv.id, &next);

        assert_eq!(
            a.status_notice.as_deref(),
            Some("Change models after this response finishes")
        );
        let live_conv = a.conversations.iter().find(|c| c.id == conv.id).unwrap();
        assert_eq!(live_conv.engine, orig_engine);
        assert_eq!(live_conv.model, orig_model);
        assert_eq!(live_conv.reasoning_effort, orig_effort);
        let sess = Ledger::open(&a.vault.ledger_path())
            .unwrap()
            .get_conversation_session(&conv.id, &AgentId::new("secretary"), orig_engine)
            .unwrap();
        assert_eq!(sess.as_deref(), Some("sess-keep"));
        a.stop_run_for_conv(&conv.id);
    });
}

#[core::prelude::v1::test]
fn atk2_invalid_model_and_effort_pairs_unreachable_via_settings_and_keyboard() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 900., false);
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |a, cx| {
            a.active_section = NavSection::Settings;
            a.set_studio_defaults(StudioDefaults {
                engine: EngineKind::Codex,
                model: "gpt-6.3-astra".into(),
                effort: ReasoningEffort::XHigh,
                ..Default::default()
            });
            cx.notify();
        });
        w.refresh();
        w.render_frame(cx);

        // Drive Settings engine pills via keyboard Enter/Space after focusing them.
        // Switching from Codex XHigh -> Claude must clamp to High (never leave XHigh).
        view.update(cx, |a, cx| {
            let mut d = a.studio_defaults.clone();
            d.engine = EngineKind::Claude;
            d.model = crate::defaults::default_model_for(EngineKind::Claude);
            a.set_studio_defaults(d);
            cx.notify();
        });
        w.refresh();
        w.render_frame(cx);
        {
            let d = &view.read(cx).studio_defaults;
            let allowed = supported_efforts(d.engine, &d.model);
            assert!(
                allowed.contains(&d.effort),
                "Claude default effort must be supported: model={} effort={:?} allowed={allowed:?}",
                d.model,
                d.effort
            );
            assert_ne!(d.effort, ReasoningEffort::XHigh);
        }

        // Switching to Agy Gemini 4 Carbon with XHigh must clamp to High & carbon-high.
        view.update(cx, |a, cx| {
            a.set_studio_defaults(StudioDefaults {
                engine: EngineKind::Agy,
                model: "gemini-4-carbon-low".into(),
                effort: ReasoningEffort::XHigh,
                ..Default::default()
            });
            cx.notify();
        });
        w.refresh();
        w.render_frame(cx);
        {
            let d = &view.read(cx).studio_defaults;
            assert_eq!(d.effort, ReasoningEffort::High);
            assert_eq!(d.model, "gemini-4-carbon-high");
        }

        // Exhaustive check: every (engine, model, effort) combination passed through
        // effective_defaults yields a catalog-valid pair (or effort-less model).
        for engine in EngineKind::ALL {
            for model in vh_runtime::available_models(engine) {
                for effort in ReasoningEffort::ALL {
                    let norm = effective_defaults(StudioDefaults {
                        engine,
                        model: model.id.clone(),
                        effort,
                        ..Default::default()
                    });
                    let valid = supported_efforts(norm.engine, &norm.model);
                    assert!(
                        valid.is_empty() || valid.contains(&norm.effort),
                        "invalid pair survived effective_defaults: {engine:?} {} {:?} -> {:?}",
                        model.id,
                        effort,
                        norm
                    );
                }
            }
        }
    })
    .unwrap();
}

#[core::prelude::v1::test]
fn atk2_model_picker_keyboard_navigation_can_focus_and_activate_items() {
    // Open the composer model picker on Home and verify a keyboard user can focus
    // and activate provider/model items (not mouse-only).
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |a, cx| {
            a.active_section = NavSection::Projects;
            a.model_menu_open = true;
            a.model_provider = Some(EngineKind::Claude);
            cx.notify();
        });
        w.refresh();
        w.render_frame(cx);
        w.refresh();
        w.render_frame(cx);

        // Press Tab repeatedly and try activating a Claude model with Enter/Space.
        let initial_engine = view.read(cx).studio_defaults.engine;
        let target_engine = if initial_engine == EngineKind::Claude {
            EngineKind::Codex
        } else {
            EngineKind::Claude
        };
        view.update(cx, |a, cx| {
            a.model_provider = Some(target_engine);
            cx.notify();
        });
        w.refresh();
        w.render_frame(cx);

        // Focus composer-model trigger and step through focus stops looking for a menu item.
        let mut switched = false;
        for _ in 0..80 {
            w.dispatch_keystroke(Keystroke::parse("tab").unwrap(), cx);
            w.refresh();
            w.render_frame(cx);
            if view.read(cx).model_menu_open {
                w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                w.refresh();
                w.render_frame(cx);
                if view.read(cx).studio_defaults.engine == target_engine {
                    switched = true;
                    break;
                }
            }
        }
        assert!(
            switched,
            "model picker menu items are not keyboard-focusable/activatable via Tab+Enter"
        );
    })
    .unwrap();
}

#[core::prelude::v1::test]
fn atk2_old_conversation_with_retired_and_default_sentinel_model() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        // 1. Old conversation with retired Claude model.
        let mut ledger = Ledger::open(&a.vault.ledger_path()).unwrap();
        let retired = ledger
            .create_conversation(vh_ledger::NewConversationParams {
                title: "Legacy retired".into(),
                project_slug: None,
                lead_agent_id: AgentId::new("secretary"),
                participants: vec![AgentId::new("secretary")],
                engine: EngineKind::Claude,
                model: Some("claude-sonnet-4-6".into()),
                reasoning_effort: ReasoningEffort::High,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .unwrap();

        // 2. Old conversation with Codex default sentinel (`model: None`).
        let codex_default = ledger
            .create_conversation(vh_ledger::NewConversationParams {
                title: "Legacy Codex default".into(),
                project_slug: None,
                lead_agent_id: AgentId::new("secretary"),
                participants: vec![AgentId::new("secretary")],
                engine: EngineKind::Codex,
                model: None,
                reasoning_effort: ReasoningEffort::Medium,
                execution_mode: ExecutionMode::Auto,
                parent_conversation_id: None,
            })
            .unwrap();
        drop(ledger);
        a.refresh_from_ledger();
        settle(a);

        // Retired model keeps its exact ID when sending.
        a.capture_requests = Some(Vec::new());
        a.open_conversation(&retired.id, cx);
        a.conv_reply_input
            .update(cx, |s, cx| s.set_value("Still works", w, cx));
        a.submit_conversation_reply(w, cx);
        let reqs = a.capture_requests.take().unwrap();
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0].model.as_deref(), Some("claude-sonnet-4-6"));
        let claude_cmd =
            vh_runtime::build_claude_cmd(std::path::Path::new("/usr/bin/claude"), &reqs[0], None);
        let args: Vec<String> = claude_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        let pos = args.iter().position(|x| x == "--model").expect("--model flag");
        assert_eq!(args[pos + 1], "claude-sonnet-4-6");

        // Legacy Codex `model: None` (default sentinel):
        // 1) Command must omit --model.
        a.capture_requests = Some(Vec::new());
        a.open_conversation(&codex_default.id, cx);
        a.conv_reply_input
            .update(cx, |s, cx| s.set_value("Check default", w, cx));
        a.submit_conversation_reply(w, cx);
        let reqs = a.capture_requests.take().unwrap();
        let codex_cmd =
            vh_runtime::build_codex_cmd(std::path::Path::new("/usr/bin/codex"), &reqs[0]);
        let c_args: Vec<String> = codex_cmd
            .get_args()
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        assert!(
            !c_args.iter().any(|x| x == "-m" || x == "--model"),
            "Codex default sentinel must omit model flag: {c_args:?}"
        );

        // 2) Picker must NOT label the built-in `"default"` sentinel as an "older model"
        //    with empty supported_efforts!
        let default_efforts = supported_efforts(EngineKind::Codex, "default");
        assert!(
            !default_efforts.is_empty(),
            "old Codex conversation with model=None ('default' sentinel) loses all effort pills and is falsely labeled 'default · older model' in the picker"
        );
    });
}

#[core::prelude::v1::test]
fn atk2_exact_model_id_reaches_each_engine_command() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        let cases = [
            (
                EngineKind::Claude,
                "claude-haiku-4-5-20251001",
                ReasoningEffort::High,
                Some("claude-haiku-4-5-20251001"),
                None::<&str>,
            ),
            (
                EngineKind::Claude,
                "claude-opus-5-5",
                ReasoningEffort::XHigh,
                Some("claude-opus-5-5"),
                Some("high"),
            ),
            (
                EngineKind::Codex,
                "gpt-6.3-astra",
                ReasoningEffort::XHigh,
                Some("gpt-6.3-astra"),
                Some("xhigh"),
            ),
            (
                EngineKind::Agy,
                "gemini-4-neon-low",
                ReasoningEffort::Low,
                Some("gemini-4-neon-low"),
                None,
            ),
            (
                EngineKind::Agy,
                "gemini-pro-orchestrator-neon",
                ReasoningEffort::High,
                Some("gemini-pro-orchestrator-neon"),
                None,
            ),
        ];
        for (engine, model_id, effort, expect_model, expect_effort) in cases {
            let d = effective_defaults(StudioDefaults {
                engine,
                model: model_id.into(),
                effort,
                ..Default::default()
            });
            let (_, conv) = a.seed_idea_project_for_render(model_id).unwrap();
            a.select_chat_model(&conv.id, &d);
            a.capture_requests = Some(Vec::new());
            a.open_conversation(&conv.id, cx);
            a.conv_reply_input
                .update(cx, |s, cx| s.set_value("ping", w, cx));
            a.submit_conversation_reply(w, cx);
            let req = a.capture_requests.take().unwrap().pop().unwrap();
            let bin = std::path::Path::new("/usr/bin/engine");
            let cmd = match engine {
                EngineKind::Claude => vh_runtime::build_claude_cmd(bin, &req, None),
                EngineKind::Codex => vh_runtime::build_codex_cmd(bin, &req),
                EngineKind::Agy => vh_runtime::build_agy_cmd(bin, &req),
            };
            let args: Vec<String> = cmd
                .get_args()
                .map(|s| s.to_string_lossy().into_owned())
                .collect();
            if let Some(m) = expect_model {
                let pos = args
                    .iter()
                    .position(|x| x == "--model" || x == "-m")
                    .unwrap_or_else(|| {
                        panic!("missing model flag for {engine:?} {model_id}: {args:?}")
                    });
                assert_eq!(args[pos + 1], m, "wrong model id for {engine:?}");
            }
            match (engine, expect_effort) {
                (EngineKind::Claude, Some(e)) => {
                    let pos = args.iter().position(|x| x == "--effort").unwrap();
                    assert_eq!(args[pos + 1], e);
                }
                (EngineKind::Claude, None) => {
                    assert!(
                        !args.iter().any(|x| x == "--effort"),
                        "effortless Claude model must omit --effort: {args:?}"
                    );
                }
                (EngineKind::Codex, Some(e)) => {
                    assert!(
                        args.iter()
                            .any(|x| x == &format!("model_reasoning_effort=\"{e}\"")),
                        "missing codex effort {e}: {args:?}"
                    );
                }
                (EngineKind::Agy, None) => {
                    assert!(
                        !args.iter().any(|x| x == "--effort"),
                        "Agy with concrete model ID must omit --effort: {args:?}"
                    );
                }
                _ => {}
            }
        }
    });
}

// =========================================================================
// 4. GPU CLEANUP ATTACKS
// =========================================================================

#[core::prelude::v1::test]
fn atk2_gpu_image_reused_across_views_after_release_reuploads_cleanly() {
    let (_, tmp, mut cx, handle, view) = studio_window(960., 720., true);
    let shared = colored_frame(1, 128, 72);
    let img_path = tmp.path().join("shared.png");
    std::fs::write(&img_path, b"placeholder").unwrap();

    // 1. Render shared image on Studio stage.
    prepare_preview(&mut cx, &view);
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, _| {
            app.frame_image = Some(Arc::clone(&shared));
        });
        w.refresh();
        w.render_frame(cx);
    })
    .unwrap();
    let shot_before = cx.capture_screenshot(handle).unwrap();

    // 2. Clear stage (release_unused_images calls window.drop_image on `shared`).
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, _| {
            app.frame_image = None;
        });
        w.refresh();
        w.render_frame(cx);
    })
    .unwrap();
    let shot_cleared = cx.capture_screenshot(handle).unwrap();
    assert_ne!(
        shot_before.as_raw(),
        shot_cleared.as_raw(),
        "clearing the stage image should visibly change the frame"
    );

    // 3. Reuse the EXACT SAME Arc<RenderImage> (same ImageId!) in another view (Lightbox)
    //    and then back on Stage; verify it re-uploads and does NOT render blank!
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, _| {
            app.lightbox_image = Some((img_path.clone(), Arc::clone(&shared)));
        });
        w.refresh();
        w.render_frame(cx);
    })
    .unwrap();
    let shot_lightbox = cx.capture_screenshot(handle).unwrap();
    // Confirm the reused image painted bright colored pixels (not blank/transparent).
    let colored_pixels = shot_lightbox
        .pixels()
        .filter(|px| {
            let [r, g, b, _] = px.0;
            (r > 180 && g < 80 && b < 80) || (b > 180 && r < 80 && g < 100)
        })
        .count();
    assert!(
        colored_pixels > 200,
        "reused image in Lightbox after drop_image rendered blank! colored_pixels={colored_pixels}"
    );

    // Also verify atlas membership in non-GPU test atlas mode.
    let (_, tmp2, mut cx2, handle2, view2) = studio_window(960., 720., false);
    let shared2 = colored_frame(2, 64, 36);
    let p2 = tmp2.path().join("shared2.png");
    prepare_preview(&mut cx2, &view2);
    cx2.update_window(handle2, |_, w, cx| {
        view2.update(cx, |app, _| app.frame_image = Some(Arc::clone(&shared2)));
        w.render_frame(cx);
        assert!(w.has_image_atlas_entry(&shared2));
        view2.update(cx, |app, _| app.frame_image = None);
        w.render_frame(cx);
        assert!(!w.has_image_atlas_entry(&shared2));
        view2.update(cx, |app, _| {
            app.lightbox_image = Some((p2, Arc::clone(&shared2)));
        });
        w.render_frame(cx);
        assert!(
            w.has_image_atlas_entry(&shared2),
            "reused Arc<RenderImage> must re-enter atlas when shown in another view"
        );
    })
    .unwrap();
}

#[core::prelude::v1::test]
fn atk2_gpu_thumbnails_reappear_after_scroll_out_and_back() {
    let (_, tmp, mut cx, handle, view) = studio_window(1000., 720., false);
    let thumb_path = tmp.path().join("chat-still.png");
    image::RgbaImage::new(64, 36).save(&thumb_path).unwrap();
    let thumb = colored_frame(7, 64, 36);

    let (conv_id, list) = cx
        .update_window(handle, |_, w, cx| {
            let (conv_id, list) = view.update(cx, |app, cx| {
                let (_, conv) = app.seed_idea_project_for_render("Scroll thumbs").unwrap();
                app.active_section = NavSection::Conversation;
                app.open_conversation(&conv.id, cx);
                let mut ledger = Ledger::open(&app.vault.ledger_path()).unwrap();
                // Message 0 has the image attachment; add 40 filler messages below it.
                ledger
                    .append_message(vh_ledger::NewMessageParams {
                        conversation_id: conv.id.clone(),
                        role: MessageRole::User,
                        agent_id: None,
                        body: "Check this still".into(),
                        thinking: vec![],
                        tool_steps: vec![],
                        changed_files: vec![thumb_path.to_string_lossy().into_owned()],
                        artifact_cards: vec![],
                        input_tokens: 0,
                        output_tokens: 0,
                        duration_ms: 0,
                        session_id: None,
                        status: MessageStatus::Completed,
                        attachments: vec![thumb_path.to_string_lossy().into_owned()],
                    })
                    .unwrap();
                for i in 0..40 {
                    ledger
                        .append_message(vh_ledger::NewMessageParams {
                            conversation_id: conv.id.clone(),
                            role: MessageRole::Assistant,
                            agent_id: Some(AgentId::new("secretary")),
                            body: format!("Filler paragraph {i}\n\nLine 2\n\nLine 3\n\nLine 4"),
                            thinking: vec![],
                            tool_steps: vec![],
                            changed_files: vec![],
                            artifact_cards: vec![],
                            input_tokens: 0,
                            output_tokens: 0,
                            duration_ms: 0,
                            session_id: None,
                            status: MessageStatus::Completed,
                            attachments: vec![],
                        })
                        .unwrap();
                }
                drop(ledger);
                app.load_messages_for_conv(&conv.id);
                let canon_path = thumb_path.canonicalize().unwrap_or_else(|_| thumb_path.clone());
                app.cache_chat_media_thumb(thumb_path.clone(), Arc::clone(&thumb));
                if canon_path != thumb_path {
                    app.cache_chat_media_thumb(canon_path, Arc::clone(&thumb));
                }
                let list = app.chat_list_state(crate::views::conversation::ChatSurface::Full);
                (conv.id, list)
            });
            // First render initializes sync_chat_list (auto-scrolls to bottom).
            w.refresh();
            w.render_frame(cx);
            // Now scroll to top where message 1 (our image message) lives.
            list.update(cx, |st, cx| st.scroll_to_item(0, cx));
            w.refresh();
            w.render_frame(cx);
            w.refresh();
            w.render_frame(cx);
            assert!(
                w.has_image_atlas_entry(&thumb),
                "thumbnail should be in atlas when message 0/1 is visible"
            );
            (conv_id, list)
        })
        .unwrap();

    // Scroll to bottom so message 0 is virtualized off-screen; render enough frames for cleanup.
    cx.update_window(handle, |_, w, cx| {
        list.update(cx, |st, cx| st.scroll_to_item(40, cx));
        for _ in 0..3 {
            w.refresh();
            w.render_frame(cx);
        }
        assert!(
            !w.has_image_atlas_entry(&thumb),
            "off-screen virtualized chat thumbnail should release from atlas after scrolling away"
        );
    })
    .unwrap();

    // Scroll back to message 0 -> thumbnail must reappear in the atlas!
    cx.update_window(handle, |_, w, cx| {
        let _ = &conv_id;
        list.update(cx, |st, cx| st.scroll_to_item(0, cx));
        w.refresh();
        w.render_frame(cx);
        w.refresh();
        w.render_frame(cx);
        assert!(
            w.has_image_atlas_entry(&thumb),
            "chat thumbnail must reappear in atlas after scrolling back into view"
        );
    })
    .unwrap();
}

#[core::prelude::v1::test]
fn atk2_gpu_preview_zoom_keyframes_repaint_same_frame() {
    use vh_timeline::{ClipKeyframe, KeyframeEasing};

    let (_, _tmp, mut cx, handle, view) = studio_window(1000., 720., true);
    let frame = colored_frame(0, 320, 180);
    prepare_preview(&mut cx, &view);
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, _| {
            app.frame_image = Some(Arc::clone(&frame));
            app.playhead_ms = 0;
            app.timeline_history.current.timeline.video_clips[0].keyframes = vec![
                ClipKeyframe {
                    time_ms: 0,
                    property: "scale".into(),
                    value: 1.0,
                    easing: KeyframeEasing::Linear,
                },
                ClipKeyframe {
                    time_ms: 2_000,
                    property: "scale".into(),
                    value: 1.8,
                    easing: KeyframeEasing::Linear,
                },
                ClipKeyframe {
                    time_ms: 2_000,
                    property: "x_offset".into(),
                    value: 0.5,
                    easing: KeyframeEasing::Linear,
                },
            ];
        });
        w.refresh();
        w.render_frame(cx);
    })
    .unwrap();
    let shot_t0 = cx.capture_screenshot(handle).unwrap();

    // Advance playhead across the zoom keyframe WITHOUT replacing `frame_image` (same ImageId).
    cx.update_window(handle, |_, w, cx| {
        view.update(cx, |app, cx| {
            app.playhead_ms = 2_000;
            cx.notify();
        });
        w.refresh();
        w.render_frame(cx);
    })
    .unwrap();
    let shot_t2 = cx.capture_screenshot(handle).unwrap();

    let diff_pixels = shot_t0
        .pixels()
        .zip(shot_t2.pixels())
        .filter(|(a, b)| a != b)
        .count();
    assert!(
        diff_pixels > 500,
        "preview zoom keyframe change on reused frame must repaint visibly: diff_pixels={diff_pixels}"
    );
}

// =========================================================================
// 5. SIDEBAR ATTACKS
// =========================================================================

#[core::prelude::v1::test]
fn atk2_sidebar_delete_dialog_copy_zero_one_many_and_external_recordings() {
    // 0, 1, many copy checks.
    let (rem0, kept0) = delete_dialog_copy(0);
    assert!(!rem0.to_ascii_lowercase().contains("recording"));
    assert!(kept0.to_ascii_lowercase().contains("outside this project"));

    let (rem1, kept1) = delete_dialog_copy(1);
    assert!(rem1.contains("1 recording stored inside"));
    assert!(kept1.to_ascii_lowercase().contains("outside this project"));

    let (rem5, kept5) = delete_dialog_copy(5);
    assert!(rem5.contains("5 recordings stored inside"));
    assert!(kept5.to_ascii_lowercase().contains("outside this project"));

    // Live ask_delete counting with:
    // - 0 inside recordings, 1 recording stored OUTSIDE the project folder
    // - 1 inside recording (plus an export in deliverables/ and cache in .cache/ that must NOT count)
    // - 3 inside recordings (nested in inputs/ and media/)
    let (_, tmp, mut cx, handle, view) = studio_window(1000., 700., false);
    let external_rec = tmp.path().join("external-camera.mov");
    std::fs::write(&external_rec, b"external").unwrap();

    update_app(&mut cx, handle, &view, |app, w, cx| {
        let slug0 = app.create_project_titled("External only").unwrap();
        // Point the project's timeline to the external recording outside the project folder.
        let mut hist = vh_timeline::TimelineHistory::load_or_init(
            &app.vault.project_dir(&slug0),
            "External only",
            &[],
        )
        .unwrap();
        let mut tl = hist.current.timeline.clone();
        tl.video_clips.push(vh_timeline::VideoTrackClip::new(
            external_rec.clone(),
            "External".into(),
            1000,
        ));
        hist.commit_timeline("test", "external", tl);
        hist.save_atomic(&app.vault.project_dir(&slug0)).unwrap();

        let slug1 = app.create_project_titled("One inside").unwrap();
        let dir1 = app.vault.project_dir(&slug1);
        std::fs::write(dir1.join("inputs/a.mp4"), b"rec1").unwrap();
        std::fs::create_dir_all(dir1.join("deliverables")).unwrap();
        std::fs::write(dir1.join("deliverables/export.mp4"), b"exp").unwrap();
        std::fs::create_dir_all(dir1.join(".cache")).unwrap();
        std::fs::write(dir1.join(".cache/proxy.mp4"), b"cache").unwrap();

        let slug3 = app.create_project_titled("Three inside").unwrap();
        let dir3 = app.vault.project_dir(&slug3);
        std::fs::write(dir3.join("inputs/a.mp4"), b"rec1").unwrap();
        std::fs::write(dir3.join("inputs/b.MOV"), b"rec2").unwrap();
        std::fs::create_dir_all(dir3.join("inputs/sub")).unwrap();
        std::fs::write(dir3.join("inputs/sub/c.wav"), b"rec3").unwrap();

        settle(app);

        app.ask_delete(&slug0, w, cx);
        assert_eq!(
            app.sidebar.confirm.as_ref().map(|c| c.2),
            Some(0),
            "recordings outside the project folder must count as 0 inside"
        );

        app.ask_delete(&slug1, w, cx);
        assert_eq!(
            app.sidebar.confirm.as_ref().map(|c| c.2),
            Some(1),
            "deliverables/ and .cache/ must not inflate inside recording count"
        );

        app.ask_delete(&slug3, w, cx);
        assert_eq!(
            app.sidebar.confirm.as_ref().map(|c| c.2),
            Some(3),
            "nested inside recordings (case-insensitive extensions) must count as 3"
        );
    });
}

#[core::prelude::v1::test]
fn atk2_sidebar_truncation_of_pinned_long_titles_at_240px_and_narrow() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1000., 700., false);
    let (pinned_ver_slug, pinned_plain_slug) = cx.update(|cx| {
        view.update(cx, |app, _| {
            let s1 = app
                .create_project_titled(
                    "Super long pinned documentary title about autumn mountains v42",
                )
                .unwrap();
            app.project_action(&s1, crate::state::sidebar::Action::Pin);
            let s2 = app
                .create_project_titled(
                    "Another extraordinarily long pinned video title without version",
                )
                .unwrap();
            app.project_action(&s2, crate::state::sidebar::Action::Pin);
            settle(app);
            app.active_section = NavSection::Projects;
            (s1, s2)
        })
    });

    for width in [240.0_f32, 208.0_f32] {
        cx.update_window(handle, |_, w, cx| {
            view.update(cx, |app, cx| {
                app.update_sidebar_width(width);
                cx.notify();
            });
            w.refresh();
            w.render_frame(cx);
            w.refresh();
            w.render_frame(cx);

            let title1 = w
                .find(SharedString::from(format!("title-false-{pinned_ver_slug}")))
                .bounds();
            let ver1 = w
                .find(SharedString::from(format!(
                    "sidebar-title-ver-{pinned_ver_slug}"
                )))
                .bounds();
            let title2 = w
                .find(SharedString::from(format!("title-false-{pinned_plain_slug}")))
                .bounds();

            assert!(
                f32::from(title1.right()) <= width + 1.0,
                "pinned versioned title overflowed {width}px sidebar: {title1:?}"
            );
            assert!(
                f32::from(ver1.size.width) > 10.0 && f32::from(ver1.right()) <= width + 1.0,
                "pinned version suffix v42 clipped at {width}px sidebar: {ver1:?}"
            );
            assert!(
                f32::from(title2.right()) <= width + 1.0
                    && f32::from(title2.size.width) >= 90.0,
                "pinned long title without version collapsed or overflowed at {width}px: {title2:?}"
            );
        })
        .unwrap();
    }
}

#[core::prelude::v1::test]
fn atk2_sidebar_delete_dialog_must_not_count_generated_work_outputs_as_recordings() {
    // Clipnic's own produce pipeline writes generated shots, mixes, and renders under
    // `work/` (`work/shots/*/clip.mp4`, `work/shots/_sound/mix.wav`, `work/out/<slug>.mp4`).
    // A project with ZERO user recordings in `inputs/` (only generated `work/` files) must
    // report 0 recordings in the delete dialog, not scare the user about losing recordings.
    let (_, _tmp, mut cx, handle, view) = studio_window(1000., 700., false);
    update_app(&mut cx, handle, &view, |app, w, cx| {
        let slug = app.create_project_titled("Generated film").unwrap();
        let dir = app.vault.project_dir(&slug);
        std::fs::create_dir_all(dir.join("work/shots/shot-01")).unwrap();
        std::fs::create_dir_all(dir.join("work/shots/_sound")).unwrap();
        std::fs::create_dir_all(dir.join("work/out")).unwrap();
        std::fs::write(dir.join("work/shots/shot-01/clip.mp4"), b"gen").unwrap();
        std::fs::write(dir.join("work/shots/_sound/mix.wav"), b"gen").unwrap();
        std::fs::write(dir.join("work/out/generated-film.mp4"), b"gen").unwrap();
        settle(app);

        app.ask_delete(&slug, w, cx);
        let count = app.sidebar.confirm.as_ref().map(|c| c.2);
        assert_eq!(
            count,
            Some(0),
            "generated pipeline outputs in work/ must not be counted as user recordings in delete dialog: got {count:?}"
        );
    });
}

#[core::prelude::v1::test]
fn atlas_timeout_retries_then_delivers_terminal_error() {
    check_helper_timeout(false);
}

#[core::prelude::v1::test]
fn w4_streaming_survives_until_idle_then_retry_hits_hard_limit() {
    check_helper_timeout(true);
}

fn check_helper_timeout(streaming: bool) {
    let (dir, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, w, cx| {
        a.mock_chat_engine = true;
        a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
            .load_ai_team()
            .unwrap();
        let (_, conv) = a.seed_idea_project_for_render("Room timeout").unwrap();
        a.sync_studio_draft(w, cx);
        a.docked_chat_input.update(cx, |s, cx| {
            s.set_value("Edit the transcript and add captions.", w, cx);
        });
        a.submit_docked_studio_chat(w, cx);
        let id = &conv.id;
        let lead = a.conv_active_run[id];
        assert_eq!(a.active_runs[&lead].agent_id.as_str(), "orchestrator");
        assert_eq!(a.steering.helpers.len(), 2);
        let helper = *a.steering.helpers.iter().next().unwrap();
        let mut senders = std::collections::HashMap::new();
        for run in a.active_runs.values_mut() {
            let (tx, rx) = std::sync::mpsc::channel();
            run.handle.rx = rx;
            senders.insert(run.run_id, tx);
        }
        let expired =
            Instant::now().checked_sub(Duration::from_secs(vh_runtime::protocol::timeout_secs() + 1)).unwrap();
        a.active_runs.get_mut(&helper).unwrap().started_at = expired;
        let limit = vh_runtime::protocol::timeout_secs();
        if streaming {
            senders[&helper].send(StreamEvent::TextDelta("Editing".into())).unwrap();
            a.tick_background();
            assert!(a.active_runs.contains_key(&helper), "streaming helper was killed");
            assert!(a.active_runs[&helper].streamed_text.contains("Editing"));
        }
        a.active_runs.get_mut(&helper).unwrap().last_output_at = expired;
        senders[&lead].send(finished_ok()).unwrap();
        a.tick_background();
        assert!(a.is_conv_running(id));
        assert_eq!(a.steering.helpers.len(), 2);
        let retry = *a
            .steering
            .helpers
            .iter()
            .find(|k| !senders.contains_key(k))
            .unwrap();
        let run = a.active_runs.get_mut(&retry).unwrap();
        let hard_limit = limit.saturating_mul(4);
        let expected = if streaming {
            run.started_at = Instant::now()
                .checked_sub(Duration::from_secs(hard_limit))
                .unwrap();
            format!("Task timed out after {hard_limit} seconds")
        } else {
            run.started_at = expired;
            run.last_output_at = expired;
            format!("Task timed out after {limit} seconds without output")
        };
        for k in &a.steering.helpers {
            if *k != retry {
                senders[k].send(finished_ok()).unwrap();
            }
        }
        a.tick_background();
        let round = &a.rounds[id];
        assert!(round.synthesizing);
        assert_eq!(round.results.len(), 2);
        let failure = round.results.iter().find(|r| r.attempt == 2).unwrap();
        assert_eq!(failure.status, vh_runtime::protocol::TaskStatus::TimedOut);
        assert_eq!(failure.error.as_ref().unwrap().message, expected);
        assert!(
            failure
                .error
                .as_ref()
                .unwrap()
                .message
                .contains("timed out")
        );
        assert_eq!(a.active_runs.len(), 1);
        a.stop_run_for_conv(id);
        assert!(!a.is_conv_running(id));
    });
}

fn council_app(test: impl FnOnce(&mut StudioApp, vh_ledger::ConversationRecord)) {
    let (dir, _tmp, mut cx, handle, view) = studio_window(1200., 800., false);
    update_app(&mut cx, handle, &view, |a, _, _| {
        a.mock_chat_engine = true;
        a.ai_roles = StudioVault::new(dir.join("../studio-vault"))
            .load_ai_team()
            .unwrap();
        a.studio_defaults.mode = ExecutionMode::Auto;
        let (_, mut conv) = a.seed_idea_project_for_render("Council").unwrap();
        conv.lead_agent_id = AgentId::new("secretary");
        conv.participants = vec![conv.lead_agent_id.clone()];
        test(a, conv);
    });
}

#[core::prelude::v1::test]
fn council_synthesis_session() {
    council_app(|a, conv| {
        a.queue_and_launch_team_round(&conv, "review", "@Dash review", None);
        assert_eq!(a.active_runs.len(), 2);
        let lead = a.conv_active_run[&conv.id];
        let agent = a.active_runs[&lead].agent_id.clone();
        for (&id, run) in &mut a.active_runs {
            let (tx, rx) = std::sync::mpsc::channel();
            run.handle.rx = rx;
            if id == lead {
                tx.send(StreamEvent::SessionStarted("planning".into()))
                    .unwrap();
            }
            tx.send(StreamEvent::TextDelta("done".into())).unwrap();
            tx.send(finished_ok()).unwrap();
        }
        a.capture_requests = Some(Vec::new());
        a.tick_background();
        let requests = a.capture_requests.as_ref().unwrap();
        assert_eq!(requests.len(), 1);
        let req = &requests[0];
        assert_eq!(req.execution_mode, ExecutionMode::Auto);
        assert_eq!(req.session_id, None);
        assert_ne!(req.system_prompt, "");
        let db = Ledger::open(&a.vault.ledger_path()).unwrap();
        assert_eq!(
            db.get_conversation_session(&conv.id, &agent, conv.engine)
                .unwrap(),
            None
        );
        assert!(
            db.list_messages(&conv.id)
                .unwrap()
                .iter()
                .all(|m| m.session_id.is_none())
        );
    });
}

#[core::prelude::v1::test]
fn council_helper_session_isolation() {
    council_app(|a, conv| {
        let vega = AgentId::new("editor");
        let dash = AgentId::new("producer");
        {
            let mut db = Ledger::open(&a.vault.ledger_path()).unwrap();
            db.upsert_conversation_session(&conv.id, &vega, conv.engine, "auto-vega")
                .unwrap();
        }
        // Check 1: ReadOnly helper must not resume a specialist's stored Auto session.
        a.rounds.insert(
            conv.id.clone(),
            vh_runtime::protocol::RoundBarrier::new(
                "id",
                "secretary",
                "review",
                &["editor".into()],
            ),
        );
        a.capture_requests = Some(Vec::new());
        a.launch_specialist(&conv, &vega, None);
        let requests = a.capture_requests.take().unwrap();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].execution_mode, ExecutionMode::ReadOnly);
        assert_eq!(
            requests[0].session_id, None,
            "ReadOnly helper must not resume stored Auto session"
        );
        a.rounds.remove(&conv.id);

        // Check 2: ReadOnly helpers must not overwrite or persist specialist sessions.
        a.queue_and_launch_team_round(&conv, "review", "@Vega @Dash review", None);
        let helpers = a.steering.helpers.clone();
        assert_eq!(helpers.len(), 2);
        for (&id, run) in &mut a.active_runs {
            let (tx, rx) = std::sync::mpsc::channel();
            run.handle.rx = rx;
            if helpers.contains(&id) {
                tx.send(StreamEvent::SessionStarted(format!(
                    "ro-{}",
                    run.agent_id.as_str()
                )))
                .unwrap();
            }
            tx.send(StreamEvent::TextDelta("done".into())).unwrap();
            tx.send(finished_ok()).unwrap();
        }
        a.tick_background();
        a.stop_run_for_conv(&conv.id);

        let db = Ledger::open(&a.vault.ledger_path()).unwrap();
        assert_eq!(
            db.get_conversation_session(&conv.id, &vega, conv.engine)
                .unwrap()
                .as_deref(),
            Some("auto-vega"),
            "ReadOnly helper must not overwrite specialist Auto session"
        );
        assert_eq!(
            db.get_conversation_session(&conv.id, &dash, conv.engine)
                .unwrap(),
            None,
            "ReadOnly helper must not persist a ReadOnly session for future Auto turns"
        );
    });
}

#[core::prelude::v1::test]
fn council_overflow() {
    council_app(|a, conv| {
        a.steering.helpers.extend([9998, 9999]);
        a.queue_and_launch_team_round(&conv, "review", "@Dash @Echo @Milo review", None);
        let queued = a.pending_team_queues[&conv.id].clone();
        assert_eq!(queued.len(), 2);
        let lead = a.conv_active_run[&conv.id];
        let mut keep = Vec::new();
        for run in a.active_runs.values_mut() {
            let (tx, rx) = std::sync::mpsc::channel();
            run.handle.rx = rx;
            keep.push(tx);
        }
        a.steering.helpers.remove(&9998);
        a.steering.helpers.remove(&9999);
        a.tick_background();
        assert!(a.active_runs.contains_key(&lead));
        for next in queued {
            assert!(a.active_runs.values().any(|run| run.agent_id == next));
        }
        assert_eq!(a.steering.helpers.len(), StudioApp::helper_limit());
        a.stop_run_for_conv(&conv.id);
    });
}

#[core::prelude::v1::test]
fn council_internal_routes() {
    council_app(|a, conv| {
        a.capture_requests = Some(Vec::new());
        let helper = AgentId::new("producer");
        a.rounds.insert(
            conv.id.clone(),
            vh_runtime::protocol::RoundBarrier::new(
                "id",
                "secretary",
                "review",
                &["producer".into()],
            ),
        );
        a.launch_specialist(&conv, &helper, None);
        a.rounds.get_mut(&conv.id).unwrap().synthesizing = true;
        a.launch_native_chat_run_for_agent(
            &conv,
            &conv.lead_agent_id,
            "report: export subtitles",
            None,
            None,
        );
        let requests = a.capture_requests.as_ref().unwrap();
        assert!(requests[0].prompt.contains("producer"));
        assert!(requests[1].prompt.contains("report: export subtitles"));
        assert!(
            a.route_inputs.iter().all(|s| s.is_empty() || s == "review"),
            "{:?}",
            a.route_inputs
        );
    });
}

#[core::prelude::v1::test]
fn council_replay() {
    council_app(|a, _| {
        a.duration_ms = 4000;
        a.range_start_ms = Some(250);
        a.range_end_ms = Some(1000);
        a.playhead_ms = 940;
        a.toggle_play();
        assert_eq!(a.playhead_ms, 250);
        a.stop_playback_streams();
    });
}

#[core::prelude::v1::test]
fn council_invalid_loop() {
    council_app(|a, _| {
        a.duration_ms = 4000;
        a.range_start_ms = Some(1000);
        a.range_end_ms = Some(1000);
        a.playhead_ms = 999;
        a.loop_playback = true;
        a.is_playing = true;
        a.tick_background();
        assert!(!a.is_playing);
        a.toggle_play();
        assert!(!a.is_playing);
    });
}

#[core::prelude::v1::test]
fn council_leave_review() {
    council_app(|a, conv| {
        let slug = conv.project_slug.unwrap();
        a.open_studio_for_project(&slug, crate::state::FilmTab::Review);
        a.is_playing = true;
        a.open_studio_for_project(&slug, crate::state::FilmTab::Media);
        assert!(!a.is_playing);
    });
}

#[core::prelude::v1::test]
fn council_caption_unlock() {
    let body = include_str!("../state.rs")
        .split("pub fn apply_caption_fixes_and_export")
        .nth(1)
        .unwrap()
        .split("let mut words")
        .next()
        .unwrap();
    assert!(body.contains("dir.unlock()"));
}

// Inject faults in the temporary fixture without exposing the ledger connection.
fn council_sql(path: &std::path::Path, sql: &str) {
    let status = std::process::Command::new("python3")
        .args(["-c", "import sqlite3, sys
with sqlite3.connect(sys.argv[1]) as db: db.execute(sys.argv[2])"])
        .arg(path)
        .arg(sql)
        .status()
        .unwrap();
    assert!(status.success());
}

#[core::prelude::v1::test]
fn council_delete_read_failure() {
    council_app(|a, conv| {
        let path = a.vault.ledger_path();
        council_sql(&path, "UPDATE messages SET body=x'ff'");
        let db = Ledger::open(&path).unwrap();
        assert!(db.list_messages(&conv.id).is_err());
        a.delete_conversation_with_undo(&conv.id);
        assert!(
            db.list_conversations()
                .unwrap()
                .iter()
                .any(|c| c.id == conv.id)
        );
        assert!(a.pending_delete.is_none());
    });
}

#[core::prelude::v1::test]
fn council_undo_retry() {
    council_app(|a, conv| {
        a.delete_conversation_with_undo(&conv.id);
        let path = a.vault.ledger_path();
        let backup = path.with_extension("backup");
        std::fs::rename(&path, &backup).unwrap();
        std::fs::create_dir(&path).unwrap();
        a.status_notice = None;
        a.undo_delete_conversation();
        std::fs::remove_dir(&path).unwrap();
        std::fs::rename(backup, &path).unwrap();
        assert!(a.pending_delete.is_some());
        assert!(a.status_notice.is_some());

        council_sql(&path, "CREATE TRIGGER fail_restore BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT, 'fixture'); END");
        a.status_notice = None;
        a.undo_delete_conversation();
        assert!(a.pending_delete.is_some());
        assert!(a.status_notice.is_some());
        council_sql(&path, "DROP TRIGGER fail_restore");
        a.undo_delete_conversation();
        assert!(a.pending_delete.is_none());
        assert!(
            !Ledger::open(&path)
                .unwrap()
                .list_messages(&conv.id)
                .unwrap()
                .is_empty()
        );
    });
}

#[core::prelude::v1::test]
fn w4_undo_preserves_sessions_and_contexts() {
    council_app(|a, conv| {
        let path = a.vault.ledger_path();
        let agent = AgentId::new("editor");
        let msg_id = {
            let mut db = Ledger::open(&path).unwrap();
            db.upsert_conversation_session(&conv.id, &agent, conv.engine, "sess-keep")
                .unwrap();
            let msg = db
                .append_message_with_context(
                    vh_ledger::NewMessageParams {
                        conversation_id: conv.id.clone(),
                        role: MessageRole::User,
                        agent_id: None,
                        body: "with context".into(),
                        thinking: vec![],
                        tool_steps: vec![],
                        changed_files: vec![],
                        artifact_cards: vec![],
                        input_tokens: 0,
                        output_tokens: 0,
                        duration_ms: 0,
                        session_id: None,
                        status: MessageStatus::Completed,
                        attachments: vec![],
                    },
                    Some(&serde_json::json!({ "system_prompt_chars": 42 })),
                )
                .unwrap();
            msg.id
        };
        a.delete_conversation_with_undo(&conv.id);
        a.undo_delete_conversation();
        let db = Ledger::open(&path).unwrap();
        assert_eq!(
            db.get_conversation_session(&conv.id, &agent, conv.engine)
                .unwrap()
                .as_deref(),
            Some("sess-keep"),
            "Undo must restore cascaded conversation_sessions"
        );
        let ctx: serde_json::Value = db
            .message_context(&msg_id)
            .unwrap()
            .expect("Undo must restore cascaded message_contexts");
        assert_eq!(ctx["system_prompt_chars"], 42);
    });
}

#[core::prelude::v1::test]
fn council_archive_only() {
    use crate::state::sidebar::Action;
    council_app(|a, conv| {
        let slug = conv.project_slug.unwrap();
        a.project_action(&slug, Action::Archive);
        let archived = a.vault.root().join("Projects/Archived");
        std::fs::create_dir_all(&archived).unwrap();
        std::fs::rename(a.vault.project_dir(&slug), archived.join(slug.as_str())).unwrap();
        a.status_notice = None;
        a.project_action(&slug, Action::Restore);
        assert!(a.sidebar.info[&slug].archived);
        assert!(a.status_notice.is_some());
    });
}

#[core::prelude::v1::test]
fn council_media_stamps() {
    council_app(|a, conv| {
        crate::jobs::STAMP_COUNT.set(0);
        a.submit_timeline_media(
            &conv.project_slug.unwrap(),
            (0..6)
                .map(|i| {
                    (
                        i.to_string(),
                        a.vault.root().join(format!("{}.mp4", i % 2)),
                        0.,
                        1.,
                    )
                })
                .collect(),
        );
        assert_eq!(crate::jobs::STAMP_COUNT.get(), 2);
    });
}

#[core::prelude::v1::test]
fn w4_title_filler() {
    for prefix in [
        "Hey, create for me",
        "Hi! Please can you make for me",
        "Hello, could you help me",
        "Would you",
        "Um, please",
    ] {
        assert_eq!(
            StudioApp::derive_conv_title(&format!("{prefix} a short uh demo video about Clipnic")),
            "A short demo video about Clipnic"
        );
    }
    assert_ne!(StudioApp::derive_conv_title("Hello").trim(), "");
    assert_eq!(
        StudioApp::derive_conv_title("Highlight umpires saying hello"),
        "Highlight umpires saying hello"
    );
}

#[core::prelude::v1::test]
fn w4_slider_drag_one_undo() {
    let (_, _tmp, mut cx, handle, view) = studio_window(1600., 1000., false);
    update_app(&mut cx, handle, &view, |a, _, _| {
        a.seed_idea_project_for_render("Slider").unwrap();
    });
    prepare_preview(&mut cx, &view);
    let (depth, scale) = update_app(&mut cx, handle, &view, |a, _, _| {
        let clip = &a.timeline_history.current.timeline.video_clips[0];
        a.selected_timeline_clip_id = Some(clip.clip_id.clone());
        let scale = clip.transform.scale;
        a.show_inspector(InspectorTab::Clip);
        (a.timeline_history.undo_count(), scale)
    });
    cx.update_window(handle, |_, w, cx| {
        w.refresh();
        w.render_frame(cx);
        crate::views::timeline_view::update_ui_state(|ui| ui.clip_section = Some("Scale"));
        w.refresh();
        w.render_frame(cx);
        let track = crate::views::docked_chat::SCALE_TRACK.take().expect("scale slider");
        let start = track.center();
        let mut dispatch = |event| {
            w.dispatch_event(event, cx);
            w.refresh();
            w.render_frame(cx);
        };
        dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: start,
            ..Default::default()
        }));
        dispatch(PlatformInput::MouseDown(MouseDownEvent {
            position: start,
            button: MouseButton::Left,
            click_count: 1,
            ..Default::default()
        }));
        for i in 1..=20 {
            dispatch(PlatformInput::MouseMove(MouseMoveEvent {
                position: point(start.x + px(i as f32 * 3.), start.y),
                pressed_button: Some(MouseButton::Left),
                ..Default::default()
            }));
        }
        dispatch(PlatformInput::MouseUp(MouseUpEvent {
            position: point(start.x, start.y + px(40.)),
            button: MouseButton::Left,
            click_count: 1,
            modifiers: Modifiers::default(),
        }));
        dispatch(PlatformInput::MouseMove(MouseMoveEvent {
            position: start,
            pressed_button: Some(MouseButton::Left),
            ..Default::default()
        }));
    })
    .unwrap();
    update_app(&mut cx, handle, &view, |a, _, _| {
        assert_eq!(a.timeline_history.undo_count(), depth + 1);
        assert!(
            a.timeline_history.current.timeline.video_clips[0]
                .transform
                .scale
                > scale
        );
        a.timeline_undo();
        assert_eq!(
            a.timeline_history.current.timeline.video_clips[0]
                .transform
                .scale,
            scale
        );
    });
}
