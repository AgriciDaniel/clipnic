use super::{
    BTreeMap, Command, EngineKind, EngineRunner, ExecutionMode, RunHandle, RunRequest,
    RuntimeError, StreamEvent, TempMcpConfigGuard, Value, VecDeque, append_codex_mcp_overrides,
    apply_run_env, claude_command, codex_effort, combine_system_and_user, find_engine_binary, mpsc,
    normalized_model, normalized_session_id, parse_claude_value, parse_codex_value,
};
use serde_json::json;
use std::io::Write;

#[derive(Debug)]
pub(super) enum Input {
    Line(Value),
    Steer(String, mpsc::Sender<bool>),
    Close,
}

impl RunHandle {
    /// A receipt resolves only when the engine echoes or acknowledges this input.
    pub fn steer(&self, text: String) -> Option<mpsc::Receiver<bool>> {
        let (tx, rx) = mpsc::channel();
        self.input.as_ref()?.send(Input::Steer(text, tx)).ok()?;
        Some(rx)
    }
}

impl EngineRunner {
    pub fn spawn_chat(&self, req: &RunRequest) -> Result<RunHandle, RuntimeError> {
        if req.engine == EngineKind::Agy {
            return self.spawn(req);
        }
        if !req.working_dir.is_dir() {
            return Err(RuntimeError::WorkingDirMissing(req.working_dir.clone()));
        }
        let binary = find_engine_binary(req.engine)
            .ok_or_else(|| RuntimeError::BinaryMissing(req.engine.as_str().into()))?;
        let guard = match (req.engine, &req.mcp_server_cmd) {
            (EngineKind::Claude, Some(mcp)) => {
                Some(TempMcpConfigGuard::write_claude_mcp_config(mcp)?)
            }
            _ => None,
        };
        let mut cmd = if req.engine == EngineKind::Claude {
            claude_command(
                &binary,
                req,
                guard.as_ref().map(TempMcpConfigGuard::path),
                true,
            )
        } else {
            let mut cmd = Command::new(binary);
            cmd.args(["app-server", "--listen", "stdio://"]);
            if let Some(mcp) = &req.mcp_server_cmd {
                append_codex_mcp_overrides(&mut cmd, mcp);
            }
            apply_run_env(&mut cmd, req);
            cmd
        };
        cmd.current_dir(&req.working_dir);
        self.spawn_stream(req.engine, cmd, guard, Some(req.clone()))
    }
}

fn user(text: &str) -> Value {
    json!({"type":"user","message":{"role":"user","content":text}})
}
fn input(text: &str) -> Value {
    json!([{"type":"text","text":text,"text_elements":[]}])
}

fn claude_writer(
    mut pipe: std::process::ChildStdin,
    rx: &mpsc::Receiver<Input>,
    prompt: &str,
) -> std::io::Result<()> {
    writeln!(pipe, "{}", user(prompt))?;
    pipe.flush()?;
    let mut stdin = Some(pipe);
    let mut receipts = VecDeque::new();
    while let Ok(event) = rx.recv() {
        match event {
            Input::Close => break,
            Input::Steer(text, reply) => {
                let Some(pipe) = stdin.as_mut() else {
                    let _ = reply.send(false);
                    continue;
                };
                writeln!(pipe, "{}", user(&text))?;
                pipe.flush()?;
                receipts.push_back((text, reply));
            }
            Input::Line(v) if v["type"] == "result" => {
                // Signal EOF, but keep resolving already written inputs until stdout closes.
                stdin.take();
                if receipts.is_empty() {
                    break;
                }
            }
            Input::Line(v) => {
                // The initial prompt is not always replayed. Only match outstanding steers.
                if receipts
                    .front()
                    .is_some_and(|(text, _)| v["message"]["content"] == *text)
                    && let Some((_, reply)) = receipts.pop_front()
                {
                    let _ = reply.send(true);
                }
            }
        }
    }
    Ok(())
}

pub(super) fn writer(
    mut pipe: std::process::ChildStdin,
    rx: &mpsc::Receiver<Input>,
    req: &RunRequest,
) -> std::io::Result<()> {
    if req.engine == EngineKind::Claude {
        return claude_writer(pipe, rx, &req.prompt);
    }
    let mut send = |line: Value| -> std::io::Result<()> {
        writeln!(pipe, "{line}")?;
        pipe.flush()
    };
    let mut pending = VecDeque::new();
    let mut receipts = BTreeMap::<u64, mpsc::Sender<bool>>::new();
    let mut next = 4;
    let mut thread_id = String::new();
    let mut turn = String::new();
    send(
        json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"clipnic","version":env!("CARGO_PKG_VERSION")}}}),
    )?;
    while let Ok(event) = rx.recv() {
        match event {
            Input::Close => break,
            Input::Steer(text, reply) => pending.push_back((text, reply)),
            Input::Line(v) => {
                if v.get("method").is_some() {
                    send(
                        json!({"id":v["id"],"error":{"code":-32601,"message":"Unsupported client request"}}),
                    )?;
                    continue;
                }
                let Some(id) = v["id"].as_u64() else { continue };
                if id < 4 && !v["error"].is_null() {
                    break;
                }
                match id {
                    1 => {
                        send(json!({"method":"initialized","params":{}}))?;
                        let sandbox = match req.execution_mode {
                            ExecutionMode::ReadOnly => "read-only",
                            ExecutionMode::FullAccess => "danger-full-access",
                            _ => "workspace-write",
                        };
                        let mut params = json!({"cwd":req.working_dir,"sandbox":sandbox,"approvalPolicy":"never","model":normalized_model(req)});
                        let method = if let Some(sid) = normalized_session_id(req) {
                            // The client only needs the thread id, not the entire transcript.
                            params["excludeTurns"] = json!(true);
                            params["threadId"] = json!(sid);
                            "thread/resume"
                        } else {
                            "thread/start"
                        };
                        send(json!({"id":2,"method":method,"params":params}))?;
                    }
                    2 => {
                        let Some(t) = v["result"]["thread"]["id"].as_str() else {
                            break;
                        };
                        t.clone_into(&mut thread_id);
                        let prompt = if normalized_session_id(req).is_some() {
                            req.prompt.clone()
                        } else {
                            combine_system_and_user(&req.system_prompt, &req.prompt)
                        };
                        let mut params = json!({"threadId":t,"input":input(&prompt)});
                        if let Some(effort) = codex_effort(req) {
                            params["effort"] = json!(effort.as_str());
                        }
                        send(json!({"id":3,"method":"turn/start","params":params}))?;
                    }
                    3 => {
                        let Some(id) = v["result"]["turn"]["id"].as_str() else {
                            break;
                        };
                        id.clone_into(&mut turn);
                    }
                    _ => {
                        if let Some(reply) = receipts.remove(&id) {
                            let _ = reply.send(v["result"]["turnId"] == turn);
                        }
                    }
                }
            }
        }
        if !turn.is_empty() {
            while let Some((text, reply)) = pending.pop_front() {
                send(
                    json!({"id":next,"method":"turn/steer","params":{"threadId":thread_id,"expectedTurnId":turn,"input":input(&text)}}),
                )?;
                receipts.insert(next, reply);
                next += 1;
            }
        }
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Protocol {
    thread: Value,
    turn: Value,
    pub done: bool,
    initialized: bool,
    pub started: bool,
    pub rpc_error: Option<String>,
    reasoning: Option<String>,
    streaming: Option<String>,
}

impl Protocol {
    pub fn unavailable(&self, stderr: &str) -> bool {
        !self.initialized
            && !self.done
            && stderr.contains("app-server")
            && ["unknown", "unrecognized", "unexpected", "not recognized"]
                .iter()
                .any(|s| stderr.to_ascii_lowercase().contains(s))
    }

    pub fn parse(
        &mut self,
        engine: EngineKind,
        line: &str,
        tx: &mpsc::Sender<Input>,
        error: &mut Option<String>,
    ) -> Vec<StreamEvent> {
        let Ok(v) = serde_json::from_str::<Value>(line) else {
            return Vec::new();
        };
        if engine == EngineKind::Claude {
            if v["type"] == "user" && v["isReplay"] == true {
                let _ = tx.send(Input::Line(v));
                return Vec::new();
            }
            let events = parse_claude_value(&v);
            if v["type"] == "result" {
                self.done = true;
                let _ = tx.send(Input::Line(v));
            } else if v["type"] == "assistant" {
                self.done = false;
            }
            return events;
        }
        if self.done {
            return Vec::new();
        }
        self.initialized = true;
        if !v["error"].is_null() && v["method"].is_null() {
            self.rpc_error = Some(line.into());
            *error = Some(
                v["error"]["message"]
                    .as_str()
                    .unwrap_or("Codex request failed")
                    .into(),
            );
            self.done = true;
            return Vec::new();
        }
        if v.get("id").is_some() {
            if v["method"].is_null() {
                if v["id"] == 2 {
                    self.thread = v["result"]["thread"]["id"].clone();
                } else if v["id"] == 3 {
                    self.turn = v["result"]["turn"]["id"].clone();
                }
            }
            let session = if v["id"] == 2 {
                self.thread
                    .as_str()
                    .map(|s| StreamEvent::SessionStarted(s.into()))
            } else {
                None
            };
            let _ = tx.send(Input::Line(v));
            return session.into_iter().collect();
        }
        let p = &v["params"];
        if self.thread.is_null() || p["threadId"] != self.thread || self.turn.is_null() {
            return Vec::new();
        }
        if v["method"] == "turn/started" && p["turn"]["id"] == self.turn {
            self.started = true;
        }
        if v["method"] == "turn/completed" && p["turn"]["id"] == self.turn {
            self.done = true;
            if p["turn"]["status"] != "completed" {
                *error = Some(
                    p["turn"]["error"]["message"]
                        .as_str()
                        .unwrap_or("Codex turn failed")
                        .into(),
                );
            }
        }
        if p["turnId"] != self.turn {
            return Vec::new();
        }
        let mut item = p["item"].clone();
        match v["method"].as_str() {
            Some("item/reasoning/summaryTextDelta") => {
                if let (Some(id), Some(delta)) = (p["itemId"].as_str(), p["delta"].as_str()) {
                    self.reasoning = Some(id.into());
                    return vec![StreamEvent::ThinkingDelta(delta.into())];
                }
                Vec::new()
            }
            Some("item/agentMessage/delta") => {
                if let (Some(id), Some(delta)) = (p["itemId"].as_str(), p["delta"].as_str()) {
                    self.streaming = Some(id.into());
                    return vec![StreamEvent::TextDelta(delta.into())];
                }
                Vec::new()
            }
            Some("item/started" | "item/completed") => {
                if item["type"] == "agentMessage"
                    && self.streaming.as_ref().is_some_and(|id| item["id"] == *id)
                {
                    self.streaming = None;
                    return Vec::new();
                }
                let kind = match item["type"].as_str() {
                    Some("agentMessage") if v["method"] == "item/completed" => "agent_message",
                    Some("commandExecution") => "command_execution",
                    Some("mcpToolCall" | "dynamicToolCall") => "mcp_tool_call",
                    Some("fileChange") => "file_change",
                    Some("reasoning") => {
                        if self.reasoning.as_ref().is_some_and(|id| item["id"] == *id) {
                            self.reasoning = None;
                            return Vec::new();
                        }
                        if let Some(parts) = item["summary"].as_array() {
                            item["text"] = json!(
                                parts
                                    .iter()
                                    .filter_map(Value::as_str)
                                    .collect::<Vec<_>>()
                                    .join("\n")
                            );
                        }
                        "reasoning"
                    }
                    _ => return Vec::new(),
                };
                item["type"] = json!(kind);
                item["exit_code"] = item["exitCode"].clone();
                item["duration_ms"] = item["durationMs"].clone();
                parse_codex_value(
                    &json!({"type":if v["method"]=="item/started"{"item.started"}else{"item.completed"},"item":item}),
                )
            }
            Some("thread/tokenUsage/updated") => {
                let u = &p["tokenUsage"]["last"];
                vec![StreamEvent::Usage {
                    input_tokens: u["inputTokens"].as_u64().unwrap_or_default(),
                    output_tokens: u["outputTokens"].as_u64().unwrap_or_default(),
                }]
            }
            _ => Vec::new(),
        }
    }
}
