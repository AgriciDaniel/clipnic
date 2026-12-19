use super::*;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum Delivery {
    #[default]
    Steer,
    Queue,
    Replace,
}

struct Pending {
    receipt: vh_runtime::protocol::Broadcast,
    agent: AgentId,
    conversation: ConversationId,
    message: QueuedChatMessage,
}

#[derive(Default)]
pub struct Steering {
    sequence: u64,
    pub(super) waiting: HashSet<ConversationId>,
    pub(super) workers: HashMap<ConversationId, Vec<vh_runtime::protocol::LinkedWorker>>,
    pub(super) productions: HashMap<ProjectSlug, ConversationId>,
    pub(super) cancelled_starts: HashSet<ProjectSlug>,
    pub(super) spawn_error: Option<String>,
    pending: Vec<Pending>,
    saving: Option<std::sync::mpsc::Receiver<Option<MessageRecord>>>,
    pub helpers: HashSet<u64>,
    pub open: HashSet<u64>,
    pub failures: HashSet<MessageId>,
    pub chips: HashMap<String, (AgentId, Instant)>,
}

impl Steering {
    pub(super) fn abandon_pending(&mut self, conversation: &ConversationId) {
        self.pending.retain(|p| &p.conversation != conversation);
    }

    pub fn needs_poll(&self) -> bool {
        !self.waiting.is_empty()
            || self.saving.is_some()
            || !self.pending.is_empty()
            || !self.chips.is_empty()
    }

    pub fn expire(&mut self, now: Instant) -> bool {
        let before = self.chips.len();
        self.chips
            .retain(|_, (_, at)| now.saturating_duration_since(*at) < Duration::from_secs(4));
        self.chips.len() != before
    }
}

impl StudioApp {
    pub fn helper_limit() -> usize {
        std::env::var("CLIPNIC_MAX_HELPERS")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(3)
            .clamp(1, 3)
    }

    pub fn stop_helper(&mut self, id: u64) {
        if !self.steering.helpers.contains(&id) {
            return;
        }
        if let Some(run) = self.active_runs.get(&id) {
            run.handle.cancel();
        }
    }

    pub(super) fn deliver_live(
        &mut self,
        conv: &ConversationRecord,
        message: QueuedChatMessage,
        delivery: Delivery,
    ) {
        if delivery == Delivery::Replace {
            self.stop_current_turn(&conv.id);
            self.dispatch_conversation_user_turn(
                conv,
                &message.body,
                &message.attachments,
                message.studio.as_ref(),
                message.timeline_tag.as_ref(),
            );
            return;
        }
        let mut note = None;
        if delivery == Delivery::Steer
            && let Some(run) = self.active_run_for_conv(&conv.id)
        {
            let (_, _, mut text) = format_user_turn_parts(&message.body, &message.attachments);
            self.append_timeline_context(&mut text, message.timeline_tag.as_ref());
            let agent = run.agent_id.clone();
            let engine = run.engine;
            let run_id = run.run_id;
            self.steering.sequence = self.steering.sequence.wrapping_add(1);
            let signal = vh_runtime::protocol::ControlSignal::Steer {
                parent_turn_id: self
                    .rounds
                    .get(&conv.id)
                    .map_or_else(|| run_id.to_string(), |r| r.id.clone()),
                seq: self.steering.sequence,
                instruction: text,
            };
            let mut receipt = signal.send(
                self.active_runs
                    .values()
                    .filter(|r| r.conv_id == conv.id)
                    .map(|r| (r.agent_id.to_string(), &r.handle)),
            );
            if receipt.poll() != Some(false) {
                self.steering.pending.push(Pending {
                    receipt,
                    agent,
                    conversation: conv.id.clone(),
                    message,
                });
                self.show_notice("Sending to all running specialists");
                return;
            }
            note = Some(if engine == EngineKind::Agy {
                "Antigravity takes this after the current step"
            } else {
                "This engine will take your message after the current turn"
            });
        }
        self.queued_messages
            .entry(conv.id.clone())
            .or_default()
            .push_back(message);
        if let Some(note) = note {
            self.show_notice(note);
        } else {
            self.show_queued_notice(&conv.id);
        }
    }

    pub(super) fn poll_steers(&mut self) -> bool {
        let mut dirty = self.steering.expire(Instant::now());
        if let Some(rx) = &self.steering.saving {
            match rx.try_recv() {
                Err(std::sync::mpsc::TryRecvError::Empty) => return dirty,
                Ok(Some(msg)) => {
                    if self.active_conversation_id.as_ref() == Some(&msg.conversation_id) {
                        if !self.messages.iter().any(|m| m.id == msg.id) {
                            self.messages.push(msg);
                        }
                        self.scroll_active_chat_to_bottom();
                    }
                    self.refresh_from_ledger();
                }
                _ => self.show_notice("Could not save the steering message"),
            }
            self.steering.saving = None;
            dirty = true;
        }
        // Serialize ledger writes without waiting on either a pipe or SQLite in the UI.
        let ready = self
            .steering
            .pending
            .iter_mut()
            .enumerate()
            .find_map(|(i, p)| p.receipt.poll().map(|ok| (i, ok)));
        let Some((index, accepted)) = ready else {
            return dirty;
        };
        let pending = self.steering.pending.remove(index);
        if !accepted {
            // Let normal turn dispatch write the user message exactly once.
            let id = pending.conversation;
            if self.is_conv_running(&id) {
                self.queued_messages
                    .entry(id)
                    .or_default()
                    .push_back(pending.message);
            } else if let Some(conv) = self.conversations.iter().find(|c| c.id == id).cloned() {
                let m = pending.message;
                self.dispatch_conversation_user_turn(
                    &conv,
                    &m.body,
                    &m.attachments,
                    m.studio.as_ref(),
                    m.timeline_tag.as_ref(),
                );
            } else {
                self.show_notice("Could not find the conversation for the steering message");
            }
            return true;
        }
        if let Some(round) = self.rounds.get_mut(&pending.conversation) {
            round.original.push_str("\nUser update: ");
            round.original.push_str(&pending.message.body);
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.steering.saving = Some(rx);
        let path = self.vault.ledger_path();
        std::thread::spawn(move || {
            let m = pending.message;
            let (body, files, _) = format_user_turn_parts(&m.body, &m.attachments);
            let params = NewMessageParams {
                conversation_id: pending.conversation.clone(),
                role: MessageRole::User,
                agent_id: Some(pending.agent),
                body,
                thinking: vec![],
                tool_steps: vec![],
                changed_files: files.clone(),
                artifact_cards: vec![],
                input_tokens: 0,
                output_tokens: 0,
                duration_ms: 0,
                session_id: None,
                status: MessageStatus::Completed,
                attachments: files,
            };
            let ctx = m.studio.map(|turn| (turn, m.timeline_tag));
            let result = Ledger::open(&path)
                .and_then(|mut ledger| ledger.append_message_with_context(params, ctx.as_ref()));
            let _ = tx.send(result.ok());
        });
        true
    }

    #[cfg(test)]
    pub fn mock_steer_receipt(&mut self, accepted: bool) {
        let (tx, rx) = std::sync::mpsc::channel();
        let run = self.active_conv_run().unwrap();
        self.steering.pending.push(Pending {
            conversation: run.conv_id.clone(),
            agent: run.agent_id.clone(),
            receipt: {
                let mut b = vh_runtime::protocol::Broadcast::default();
                b.add(run.agent_id.to_string(), Some(rx));
                b
            },
            message: QueuedChatMessage {
                body: "Hold the title for two seconds".into(),
                studio: None,
                attachments: vec![],
                timeline_tag: None,
            },
        });
        tx.send(accepted).unwrap();
    }
}
