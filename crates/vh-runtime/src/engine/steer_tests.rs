#[test]
fn live_steering_protocols_close_input() {
    for engine in [EngineKind::Claude, EngineKind::Codex, EngineKind::Agy] {
        let mut req = sample_run_request(engine);
        req.working_dir = std::env::temp_dir();
        let mut cmd = Command::new("python3");
        cmd.args(["-c",r"
import json,sys
def read(): return json.loads(sys.stdin.readline())
def send(**kw): print(json.dumps(kw),flush=True)
if sys.argv[1]=='claude':
    assert read()['message']['content']=='Inspect project timeline'
    line=read()
    assert line['message']['content']=='change\nnow'
    send(**line,isReplay=True)
    send(type='result',result='done',is_error=False)
elif sys.argv[1]=='codex':
    assert read()['method']=='initialize'
    send(id=1,result={})
    assert read()['method']=='initialized'
    assert read()['method']=='thread/start'
    send(id=2,result={'thread':{'id':'thread'}})
    assert read()['method']=='turn/start'
    send(id=3,result={'turn':{'id':'turn'}})
    v=read()
    assert v['method']=='turn/steer'
    p=v['params']
    assert p['threadId']=='thread' and p['expectedTurnId']=='turn' and p['input'][0]['text']=='change\nnow'
    send(id=v['id'],result={'turnId':'turn'})
    send(method='item/completed',params={'threadId':'thread','turnId':'turn','item':{'type':'agentMessage','text':'done'}})
    send(method='turn/completed',params={'threadId':'thread','turn':{'id':'turn','status':'completed'}})
else:
    send(event='result',result={'response':'done','status':'SUCCESS'})
assert sys.stdin.read()==''
",engine.as_str()]);
        let handle = EngineRunner::new()
            .spawn_stream(
                engine,
                cmd,
                None,
                (engine != EngineKind::Agy).then_some(req),
            )
            .unwrap();
        let receipt = handle.steer("change\nnow".into());
        if engine == EngineKind::Agy {
            assert!(receipt.is_none());
        } else {
            assert!(
                receipt
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap()
            );
        }
        loop {
            if let StreamEvent::Finished { ok, error, .. } =
                handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
            {
                assert!(ok, "{error:?}");
                break;
            }
        }
        assert_eq!(handle.response_snapshot(), "done");
    }
}

#[cfg(unix)]
#[test]
fn unavailable_server_uses_exec_without_input() {
    let dir = tempfile::tempdir().unwrap();
    let bin = dir.path().join("fake-codex");
    std::fs::write(
        &bin,
        r#"#!/bin/sh
if [ "$1" = app-server ]; then
    echo 'unrecognized subcommand app-server' >&2
    exit 2
fi
test "$1" = exec || exit 3
read -r line && exit 4
echo '{"type":"item.completed","item":{"type":"agent_message","text":"fallback"}}'
"#,
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut cmd = Command::new(bin);
    cmd.arg("app-server");
    let mut req = sample_run_request(EngineKind::Codex);
    req.working_dir = dir.path().into();
    let handle = EngineRunner::new()
        .spawn_stream(req.engine, cmd, None, Some(req))
        .unwrap();
    loop {
        if let StreamEvent::Finished { ok, error, .. } =
            handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
        {
            assert!(ok, "{error:?}");
            break;
        }
    }
    assert_eq!(handle.response_snapshot(), "fallback");
    assert!(handle.steer("late".into()).is_none());
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    // SAFETY: kill with signal 0 only probes process existence.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 }
}

#[cfg(unix)]
fn wait_pid_dead(pid: u32, timeout: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < timeout {
        if !pid_alive(pid) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    !pid_alive(pid)
}

#[cfg(unix)]
#[test]
fn atk2_steer_during_tool_call_claude_and_codex() {
    for engine in [EngineKind::Claude, EngineKind::Codex] {
        let mut req = sample_run_request(engine);
        req.working_dir = std::env::temp_dir();
        let mut cmd = Command::new("python3");
        cmd.args([
            "-c",
            r"
import json, sys
def read(): return json.loads(sys.stdin.readline())
def send(**kw): print(json.dumps(kw), flush=True)
if sys.argv[1] == 'claude':
    assert read()['message']['content'] == 'Inspect project timeline'
    send(type='assistant', message={'content': [{'type': 'tool_use', 'id': 'call_1', 'name': 'Bash', 'input': {'command': 'sleep 1'}}]})
    line = read()
    assert line['message']['content'] == 'use tighter cuts'
    send(**line, isReplay=True)
    send(type='user', message={'content': [{'type': 'tool_result', 'tool_use_id': 'call_1', 'content': 'ok'}]})
    send(type='assistant', message={'content': [{'type': 'text', 'text': 'applied tighter cuts'}]})
    send(type='result', result='applied tighter cuts', is_error=False)
else:
    assert read()['method'] == 'initialize'
    send(id=1, result={})
    assert read()['method'] == 'initialized'
    assert read()['method'] == 'thread/start'
    send(id=2, result={'thread': {'id': 'thr_1'}})
    assert read()['method'] == 'turn/start'
    send(id=3, result={'turn': {'id': 'turn_1'}})
    send(method='item/started', params={'threadId': 'thr_1', 'turnId': 'turn_1', 'item': {'id': 'cmd_1', 'type': 'commandExecution', 'command': 'ls'}})
    v = read()
    assert v['method'] == 'turn/steer'
    assert v['params']['expectedTurnId'] == 'turn_1'
    send(id=v['id'], result={'turnId': 'turn_1'})
    send(method='item/completed', params={'threadId': 'thr_1', 'turnId': 'turn_1', 'item': {'id': 'cmd_1', 'type': 'commandExecution', 'command': 'ls', 'exitCode': 0, 'durationMs': 10}})
    send(method='item/completed', params={'threadId': 'thr_1', 'turnId': 'turn_1', 'item': {'id': 'msg_1', 'type': 'agentMessage', 'text': 'applied tighter cuts'}})
    send(method='turn/completed', params={'threadId': 'thr_1', 'turn': {'id': 'turn_1', 'status': 'completed'}})
assert sys.stdin.read() == ''
",
            engine.as_str(),
        ]);
        let handle = EngineRunner::new()
            .spawn_stream(engine, cmd, None, Some(req))
            .unwrap();
        let mut saw_tool = false;
        let mut receipt = None;
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            match handle.rx.recv_timeout(Duration::from_millis(200)) {
                Ok(StreamEvent::ToolStep { .. }) => {
                    saw_tool = true;
                    if receipt.is_none() {
                        receipt = handle.steer("use tighter cuts".into());
                    }
                }
                Ok(StreamEvent::Finished { ok, error, .. }) => {
                    assert!(ok, "{engine:?} failed: {error:?}");
                    break;
                }
                Ok(_) => {}
                Err(e) => panic!("{engine:?} timed out waiting for tool/finish: {e}"),
            }
        }
        assert!(saw_tool, "{engine:?} should emit ToolStep");
        assert!(
            receipt
                .expect("steer receipt")
                .recv_timeout(Duration::from_secs(3))
                .unwrap(),
            "{engine:?} steer during tool call should be acknowledged"
        );
        assert_eq!(handle.response_snapshot(), "applied tighter cuts");
    }
}

#[cfg(unix)]
#[test]
fn atk2_claude_steer_between_turns_after_first_result_is_not_dropped() {
    // When a steer arrives right as Claude finishes turn 1 and emits a `result`,
    // Claude reads the already-written steer line from stdin, replays it, and
    // executes turn 2 before exiting. Protocol::parse currently sets self.done=true
    // on the first `result` and drops both the replay receipt and all of turn 2.
    let mut req = sample_run_request(EngineKind::Claude);
    req.working_dir = std::env::temp_dir();
    let mut cmd = Command::new("python3");
    cmd.args([
        "-c",
        r"
import json, sys
def read(): return json.loads(sys.stdin.readline())
def send(**kw): print(json.dumps(kw), flush=True)
assert read()['message']['content'] == 'Inspect project timeline'
# Wait for the steer line to already be in stdin before emitting turn 1 result.
steer = read()
send(type='assistant', message={'content': [{'type': 'text', 'text': 'turn-one '}]})
send(type='result', result='turn-one ', is_error=False)
# Now Claude processes the already-received steer line as turn 2.
send(**steer, isReplay=True)
send(type='assistant', message={'content': [{'type': 'text', 'text': 'turn-two'}]})
send(type='result', result='turn-two', is_error=False)
",
    ]);
    let handle = EngineRunner::new()
        .spawn_stream(EngineKind::Claude, cmd, None, Some(req))
        .unwrap();
    let receipt = handle.steer("follow up between turns".into()).unwrap();
    loop {
        if let StreamEvent::Finished { ok, error, .. } =
            handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
        {
            assert!(ok, "{error:?}");
            break;
        }
    }
    assert_eq!(
        receipt.recv_timeout(Duration::from_secs(2)),
        Ok(true),
        "steer written before turn 1 result and replayed by Claude must be acknowledged"
    );
    assert!(
        handle.response_snapshot().contains("turn-two"),
        "turn 2 output after between-turns steer must not be dropped: {:?}",
        handle.response_snapshot()
    );
}

#[cfg(unix)]
#[test]
fn atk2_rapid_double_steer_claude_and_codex() {
    for engine in [EngineKind::Claude, EngineKind::Codex] {
        let mut req = sample_run_request(engine);
        req.working_dir = std::env::temp_dir();
        let mut cmd = Command::new("python3");
        cmd.args([
            "-c",
            r"
import json, sys
def read(): return json.loads(sys.stdin.readline())
def send(**kw): print(json.dumps(kw), flush=True)
if sys.argv[1] == 'claude':
    assert read()['message']['content'] == 'Inspect project timeline'
    first = read()
    second = read()
    assert first['message']['content'] == 'steer one'
    assert second['message']['content'] == 'steer two'
    send(**first, isReplay=True)
    send(**second, isReplay=True)
    send(type='result', result='both applied', is_error=False)
else:
    assert read()['method'] == 'initialize'
    send(id=1, result={})
    assert read()['method'] == 'initialized'
    assert read()['method'] == 'thread/start'
    send(id=2, result={'thread': {'id': 't1'}})
    assert read()['method'] == 'turn/start'
    send(id=3, result={'turn': {'id': 'u1'}})
    a = read()
    b = read()
    assert a['method'] == 'turn/steer' and b['method'] == 'turn/steer'
    assert a['params']['input'][0]['text'] == 'steer one'
    assert b['params']['input'][0]['text'] == 'steer two'
    send(id=a['id'], result={'turnId': 'u1'})
    send(id=b['id'], result={'turnId': 'u1'})
    send(method='item/completed', params={'threadId': 't1', 'turnId': 'u1', 'item': {'type': 'agentMessage', 'text': 'both applied'}})
    send(method='turn/completed', params={'threadId': 't1', 'turn': {'id': 'u1', 'status': 'completed'}})
assert sys.stdin.read() == ''
",
            engine.as_str(),
        ]);
        let handle = EngineRunner::new()
            .spawn_stream(engine, cmd, None, Some(req))
            .unwrap();
        let r1 = handle.steer("steer one".into()).unwrap();
        let r2 = handle.steer("steer two".into()).unwrap();
        assert_eq!(r1.recv_timeout(Duration::from_secs(5)), Ok(true));
        assert_eq!(r2.recv_timeout(Duration::from_secs(5)), Ok(true));
        loop {
            if let StreamEvent::Finished { ok, error, .. } =
                handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
            {
                assert!(ok, "{engine:?}: {error:?}");
                break;
            }
        }
        assert_eq!(handle.response_snapshot(), "both applied");
    }
}

#[cfg(unix)]
#[test]
fn atk2_claude_steer_with_same_text_as_initial_prompt_when_no_initial_replay() {
    // If Claude does not echo the initial prompt (or only echoes the steer),
    // steering with the same text as req.prompt is mistakenly consumed by `initial_echo`.
    let mut req = sample_run_request(EngineKind::Claude);
    req.prompt = "continue".into();
    req.working_dir = std::env::temp_dir();
    let mut cmd = Command::new("python3");
    cmd.args([
        "-c",
        r"
import json, sys
def read(): return json.loads(sys.stdin.readline())
def send(**kw): print(json.dumps(kw), flush=True)
assert read()['message']['content'] == 'continue'
steer = read()
assert steer['message']['content'] == 'continue'
send(**steer, isReplay=True)
send(type='result', result='ok', is_error=False)
assert sys.stdin.read() == ''
",
    ]);
    let handle = EngineRunner::new()
        .spawn_stream(EngineKind::Claude, cmd, None, Some(req))
        .unwrap();
    let receipt = handle.steer("continue".into()).unwrap();
    loop {
        if let StreamEvent::Finished { ok, error, .. } =
            handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
        {
            assert!(ok, "{error:?}");
            break;
        }
    }
    assert_eq!(
        receipt.recv_timeout(Duration::from_secs(2)),
        Ok(true),
        "steer matching initial prompt text must still acknowledge when replayed"
    );
}

#[cfg(unix)]
fn isolated_test_passed(out: &std::process::Output) -> bool {
    out.status.success()
        && String::from_utf8_lossy(&out.stdout)
            .lines()
            .any(|line| line.starts_with("test result: ok. 1 passed;"))
}

#[cfg(unix)]
#[test]
fn wave4_reject_empty_reexec() {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "missing_test_after_rename"])
        .output()
        .unwrap();
    assert!(out.status.success());
    assert!(!isolated_test_passed(&out));
}

#[cfg(unix)]
#[test]
fn atk2_stdin_closed_and_no_leaked_child_or_fd_on_every_exit_path() {
    // Isolate process-wide /proc/self/fd counting from parallel tests in the same binary.
    if std::env::var_os("CLIPNIC_ATK2_FD_CHILD").is_none() {
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "engine::tests::atk2_stdin_closed_and_no_leaked_child_or_fd_on_every_exit_path",
            ])
            .env("CLIPNIC_ATK2_FD_CHILD", "1")
            .output()
            .unwrap();
        assert!(
            isolated_test_passed(&status),
            "isolated fd-leak child failed: {status:?}"
        );
        return;
    }

    let count_open_fds = || {
        std::fs::read_dir("/proc/self/fd").map_or(0, std::iter::Iterator::count)
    };
    let baseline_fds = count_open_fds();

    // Path 1: Codex handshake error (id 2 error) closes stdin and reaps child.
    {
        let mut req = sample_run_request(EngineKind::Codex);
        req.working_dir = std::env::temp_dir();
        let mut cmd = Command::new("python3");
        cmd.args([
            "-c",
            r"
import json, sys
def read(): return json.loads(sys.stdin.readline())
def send(**kw): print(json.dumps(kw), flush=True)
assert read()['method'] == 'initialize'
send(id=1, result={})
assert read()['method'] == 'initialized'
assert read()['method'] == 'thread/start'
send(id=2, error={'code': -32000, 'message': 'bad model'})
assert sys.stdin.read() == ''
",
        ]);
        let handle = EngineRunner::new()
            .spawn_stream(EngineKind::Codex, cmd, None, Some(req))
            .unwrap();
        let pid = handle.process_group().expect("pgid");
        loop {
            if let StreamEvent::Finished { ok, error, .. } =
                handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
            {
                assert!(!ok);
                assert!(error.as_deref().unwrap_or("").contains("bad model"));
                break;
            }
        }
        assert!(wait_pid_dead(pid, Duration::from_secs(3)), "child leaked on handshake error");
    }

    // Path 2: Cancellation via handle.cancel() closes stdin and reaps child.
    {
        let mut req = sample_run_request(EngineKind::Claude);
        req.working_dir = std::env::temp_dir();
        let mut cmd = Command::new("python3");
        cmd.args([
            "-c",
            r#"
import sys, time
sys.stdin.readline()
print('{"type":"system","session_id":"s1"}', flush=True)
# Block waiting for stdin EOF or signal.
sys.stdin.read()
time.sleep(10)
"#,
        ]);
        let handle = EngineRunner::new()
            .spawn_stream(EngineKind::Claude, cmd, None, Some(req))
            .unwrap();
        let pid = handle.process_group().expect("pgid");
        let _ = handle.rx.recv_timeout(Duration::from_secs(3)).unwrap();
        handle.cancel();
        loop {
            if let StreamEvent::Finished { ok, .. } =
                handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
            {
                assert!(!ok);
                break;
            }
        }
        assert!(wait_pid_dead(pid, Duration::from_secs(3)), "child leaked on cancel");
    }

    // Path 3: Child crashes early before result; writer exits and child is reaped.
    {
        let mut req = sample_run_request(EngineKind::Claude);
        req.working_dir = std::env::temp_dir();
        let mut cmd = Command::new("python3");
        cmd.args([
            "-c",
            "import sys; sys.stdin.readline(); sys.stderr.write('boom\\n'); sys.exit(7)",
        ]);
        let handle = EngineRunner::new()
            .spawn_stream(EngineKind::Claude, cmd, None, Some(req))
            .unwrap();
        let pid = handle.process_group().expect("pgid");
        loop {
            if let StreamEvent::Finished { ok, exit_code, .. } =
                handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
            {
                assert!(!ok);
                assert_eq!(exit_code, 7);
                break;
            }
        }
        assert!(wait_pid_dead(pid, Duration::from_secs(3)), "child leaked on crash");
    }

    // Path 4: Dropping RunHandle mid-run terminates and reaps child cleanly.
    {
        let mut req = sample_run_request(EngineKind::Codex);
        req.working_dir = std::env::temp_dir();
        let mut cmd = Command::new("python3");
        cmd.args(["-c", "import time; time.sleep(30)"]);
        let handle = EngineRunner::new()
            .spawn_stream(EngineKind::Codex, cmd, None, Some(req))
            .unwrap();
        let pid = handle.process_group().expect("pgid");
        drop(handle);
        assert!(wait_pid_dead(pid, Duration::from_secs(3)), "child leaked on drop");
    }

    // The count is process wide and other tests open files in parallel, so wait for it to
    // settle: a real leak keeps the extra pipes open for good.
    let settle = std::time::Instant::now();
    let mut after_fds = count_open_fds();
    while after_fds > baseline_fds + 2 && settle.elapsed() < Duration::from_secs(15) {
        std::thread::sleep(Duration::from_millis(50));
        after_fds = count_open_fds();
    }
    assert!(
        after_fds <= baseline_fds + 2,
        "possible fd leak across exit paths: before={baseline_fds}, after={after_fds}"
    );
}

#[cfg(unix)]
#[test]
fn atk2_codex_fallback_blocked_after_init_and_handles_missing_app_server() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join("exec-ran");
    let bin = dir.path().join("fake-codex-init-err");
    std::fs::write(
        &bin,
        format!(
            r#"#!/bin/sh
if [ "$1" = app-server ]; then
    read -r _
    echo '{{"id":1,"result":{{}}}}'
    read -r _
    read -r _
    echo '{{"id":2,"error":{{"code":-32000,"message":"unexpected app-server crash"}}}}'
    echo 'unexpected app-server error' >&2
    exit 1
fi
touch '{}'
exit 0
"#,
            marker.display()
        ),
    )
    .unwrap();
    std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut cmd = Command::new(&bin);
    cmd.arg("app-server");
    let mut req = sample_run_request(EngineKind::Codex);
    req.working_dir = dir.path().into();
    let handle = EngineRunner::new()
        .spawn_stream(req.engine, cmd, None, Some(req))
        .unwrap();
    loop {
        if let StreamEvent::Finished { ok, .. } =
            handle.rx.recv_timeout(Duration::from_secs(5)).unwrap()
        {
            assert!(!ok);
            break;
        }
    }
    assert!(
        !marker.exists(),
        "must never fall back to codex exec after handshake initialized"
    );
}

fn resume_server(mode: &str, vault: &Path) -> RunHandle {
    let mut req = sample_run_request(EngineKind::Codex);
    req.session_id = Some("prior".into());
    req.studio_env
        .insert("CLIPNIC_VAULT".into(), vault.display().to_string());
    let mut cmd = Command::new("python3");
    cmd.args(["-c",r"
import sys,json,time
def read(): return json.loads(sys.stdin.readline())
def send(**v): print(json.dumps(v),flush=True)
mode=sys.argv[1]
assert read()['method']=='initialize'
send(id=1,result={})
assert read()['method']=='initialized'
resume=read()
assert resume['method']=='thread/resume' and resume['params']['threadId']=='prior'
if mode=='large': assert resume['params']['excludeTurns']
if mode=='error':
    send(id=None,error=dict(code=-32001,message='bad model\nsecond line',data=dict(detail='raw')))
    time.sleep(50)
send(id=2,result=dict(thread=dict(id='prior',preview='x'*(600000 if mode=='large' else 0))))
assert read()['method']=='turn/start'
send(id=3,result=dict(turn=dict(id='new')))
if mode=='silent':
    time.sleep(50)
send(method='turn/started',params=dict(threadId='prior',turn=dict(id='new')))
def item(method,**data):send(method='item/'+method,params=dict(threadId='prior',turnId='new',**data))
item('reasoning/summaryTextDelta',itemId='r',delta='plan')
item('completed',item=dict(type='reasoning',id='r',summary=['plan']))
item('started',item=dict(type='commandExecution',id='c',command='pwd'))
item('started',item=dict(type='mcpToolCall',id='m',server='studio',tool='list'))
item('completed',item=dict(type='fileChange',changes=[dict(path='cut')]))
item('agentMessage/delta',itemId='a',delta='done')
if mode=='events':
    # Completion cannot release buffered events. Wait for the live consumer first.
    steer=read()
    assert steer['method']=='turn/steer'
    send(id=steer['id'],result=dict(turnId='new'))
item('completed',item=dict(type='agentMessage',id='a',text='done'))
send(method='turn/completed',params=dict(threadId='prior',turn=dict(id='new',status='completed')))
assert sys.stdin.read()==''
", mode]);
    EngineRunner::new()
        .spawn_stream(req.engine, cmd, None, Some(req))
        .unwrap()
}

#[test]
fn codex_resume_large_reply() {
    let dir = tempfile::tempdir().unwrap();
    let handle = resume_server("large", dir.path());
    loop {
        if let StreamEvent::Finished { ok, error, .. } =
            handle.rx.recv_timeout(Duration::from_secs(4)).unwrap()
        {
            assert!(ok, "{error:?}");
            break;
        }
    }
    assert_eq!(handle.response_snapshot(), "done");
}

#[test]
fn codex_resume_card_events() {
    let dir = tempfile::tempdir().unwrap();
    let handle = resume_server("events", dir.path());
    let mut steps = Vec::new();
    loop {
        match handle.rx.recv_timeout(Duration::from_secs(4)).unwrap() {
            StreamEvent::ThinkingDelta(t) | StreamEvent::ChangedFile(t) => steps.push(t),
            StreamEvent::TextDelta(t) => {
                assert_eq!(steps, ["plan", "command", "studio:list", "cut"]);
                steps.push(t);
                let receipt = handle.steer("continue".into()).unwrap();
                assert!(receipt.recv_timeout(Duration::from_secs(4)).unwrap());
            }
            StreamEvent::ToolStep { record, .. } => steps.push(record.name),
            StreamEvent::Finished { ok, error, .. } => {
                assert!(ok, "{error:?}");
                break;
            }
            _ => {}
        }
    }
    assert_eq!(steps, ["plan", "command", "studio:list", "cut", "done"]);
}

#[test]
fn codex_resume_rpc_error() {
    let dir = tempfile::tempdir().unwrap();
    let handle = resume_server("error", dir.path());
    let StreamEvent::Finished {
        ok: false,
        error: Some(message),
        ..
    } = handle.rx.recv_timeout(Duration::from_secs(4)).unwrap()
    else {
        panic!()
    };
    assert_eq!(message, "Codex did not start the turn: bad model");
    let log = std::fs::read_to_string(dir.path().join("_system/logs/failures.jsonl")).unwrap();
    assert!(log.contains("-32001") && log.contains("raw") && log.contains("second line"));
}

#[test]
fn codex_resume_silent_after_ack() {
    let dir = tempfile::tempdir().unwrap();
    let handle = resume_server("silent", dir.path());
    loop {
        if let StreamEvent::Finished { ok, error, .. } =
            handle.rx.recv_timeout(Duration::from_secs(35)).unwrap()
        {
            assert!(!ok);
            assert!(
                error
                    .unwrap()
                    .contains("Codex did not start the turn: no turn/started")
            );
            break;
        }
    }
}
