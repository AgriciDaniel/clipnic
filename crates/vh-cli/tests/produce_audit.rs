//! Reliability audit tests for `clipnic produce` failure modes (Audit C2).
//! Uses only a fake local engine script; never calls live models or Daniel's live vault.

#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;
use vh_core::{
    CameraMotionPreset, HybridStoryboard, MixedMediaPass, VideoEngineKind, VisualCarrierKind,
};

const SLUG: &str = "audit-produce";

const FAKE_ENGINE: &str = r#"#!/usr/bin/env bash
set -u
prompt=""
for a in "$@"; do case "$a" in -p=*) prompt="${a#-p=}";; esac; done
field() { printf '%s\n' "$prompt" | sed -n "$1" | head -1; }
kind=$(field 's/^Run kind: //p')
dir=$(field 's/^Shot folder: //p')
ctl=work/fake
mkdir -p "$ctl"
usage='{"event":"result","result":{"status":"OK","usage":{"input_tokens":1000,"output_tokens":50},"response":"done"}}'
if [ "$kind" = "check" ]; then
  echo "check" >> "$ctl/calls.log"
  printf '{"event":"result","result":{"status":"OK","usage":{"input_tokens":2000,"output_tokens":80},"response":"{\"verdict\":\"ship\",\"summary\":\"ok\",\"shots\":[]}"}}\n'
  exit 0
fi
id=${dir##*/}
echo "$kind $id" >> "$ctl/calls.log"
mkdir -p "$dir"
n=$(( $(cat "$ctl/$id.attempts" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$ctl/$id.attempts"
mode=""; [ -f "$ctl/$id.mode" ] && mode=$(cat "$ctl/$id.mode")
if [ "$mode" = idle ]; then
  echo $$ > "$ctl/agent-1.pid"
  sleep 300 &
  echo $! > "$ctl/child-1.pid"
  wait
  exit 0
fi
printf '%s' "$prompt" > "$dir/prompt-$n.txt"
dur=$(field 's/^- Duration: \([0-9]*\) ms.*/\1/p')
size=$(field 's/^- Size: \([0-9]*x[0-9]*\),.*/\1/p')
fps=$(field 's/.*frame rate: \([0-9]*\) fps.*/\1/p')
[ -f "$ctl/sleep" ] && sleep "$(cat "$ctl/sleep")"
make_clip() {
  ffmpeg -nostdin -v error -y -f lavfi -i "testsrc2=size=$2:rate=$3" \
    -t "$(awk "BEGIN{printf \"%.3f\", $1/1000}")" \
    -pix_fmt yuv420p -c:v libx264 -preset ultrafast "$4"
}
case "$mode" in
  hang)
    echo $$ > "$dir/agent-$n.pid"
    echo $$ > "$dir/agent.pid"
    sleep 300 &
    echo $! > "$dir/child-$n.pid"
    echo $! > "$dir/child.pid"
    wait
    exit 0;;
  hang_once)
    if [ "$n" -eq 1 ]; then
      printf 'partial render' > "$dir/clip.mp4"
      echo $$ > "$dir/agent.pid"
      sleep 300 &
      echo $! > "$dir/child.pid"
      wait
      exit 0
    fi;;
  always_fail)
    echo '{"status":"failed","notes":"ALWAYS_FAIL_99"}' > "$dir/result.json"
    echo "$usage"; exit 0;;
  empty_clip)
    : > "$dir/clip.mp4"
    echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"empty\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  corrupt_clip)
    printf 'not a valid mp4 file\n' > "$dir/clip.mp4"
    echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"corrupt\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  wrong_dims)
    make_clip "$dur" "640x360" "$fps" "$dir/clip.mp4"
    echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"dims\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  wrong_fps)
    make_clip "$dur" "$size" "24" "$dir/clip.mp4"
    echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"fps\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  audio_only_clip)
    ffmpeg -nostdin -v error -y -f lavfi -i "sine=frequency=440:duration=1" -c:a aac "$dir/clip.mp4"
    echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"audio_only\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  dir_as_clip)
    mkdir -p "$dir/clip.mp4"
    echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"dir\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  missing_clip)
    echo "{\"status\":\"ok\",\"clip\":\"$dir/missing.mp4\",\"overlay\":null,\"notes\":\"missing\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  short_mono_sound)
    ffmpeg -nostdin -v error -y -f lavfi -i "sine=frequency=440:duration=0.1" -ac 1 -ar 8000 "$dir/mix.wav"
    echo "{\"status\":\"ok\",\"audio\":\"$dir/mix.wav\",\"notes\":\"short mono\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  sound_44k_slightly_long)
    ffmpeg -nostdin -v error -y -f lavfi -i "sine=frequency=440:duration=2.5" -ac 2 -ar 44100 "$dir/mix.wav"
    echo "{\"status\":\"ok\",\"audio\":\"$dir/mix.wav\",\"notes\":\"44k slightly long\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  sound_slightly_short)
    ffmpeg -nostdin -v error -y -f lavfi -i "sine=frequency=440:duration=9.5" -ac 2 -ar 48000 "$dir/mix.wav"
    echo "{\"status\":\"ok\",\"audio\":\"$dir/mix.wav\",\"notes\":\"slightly short\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  sound_too_long)
    ffmpeg -nostdin -v error -y -f lavfi -i "sine=frequency=440:duration=6.0" -ac 2 -ar 48000 "$dir/mix.wav"
    echo "{\"status\":\"ok\",\"audio\":\"$dir/mix.wav\",\"notes\":\"too long\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  empty_sound)
    : > "$dir/mix.wav"
    echo "{\"status\":\"ok\",\"audio\":\"$dir/mix.wav\",\"notes\":\"empty\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
  video_as_sound)
    make_clip "1000" "320x180" "30" "$dir/mix.mp4"
    echo "{\"status\":\"ok\",\"audio\":\"$dir/mix.mp4\",\"notes\":\"video only\"}" > "$dir/result.json"
    echo "$usage"; exit 0;;
esac
if [ "$kind" = "sound" ]; then
  secs=$(field 's/.* and runs \([0-9.]*\) s\..*/\1/p')
  ffmpeg -nostdin -v error -y -f lavfi -i "sine=frequency=440:duration=$secs" -ac 2 -ar 48000 "$dir/mix.wav"
  echo "{\"status\":\"ok\",\"audio\":\"$dir/mix.wav\",\"notes\":\"fake\"}" > "$dir/result.json"
else
  make_clip "$dur" "$size" "$fps" "$dir/clip.mp4"
  echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"fake\"}" > "$dir/result.json"
fi
echo "$usage"
"#;

struct Fixture {
    tmp: tempfile::TempDir,
    vault: PathBuf,
    project: PathBuf,
    fake: PathBuf,
}

fn fixture(shots: &[(&str, u64)], with_sound: bool) -> Fixture {
    let tmp = tempfile::tempdir().expect("tmp");
    let vault = tmp.path().join("vault");
    let project = vault.join("Projects/Active").join(SLUG);
    fs::create_dir_all(&vault).expect("mkdir");
    let created = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .arg("--vault")
        .arg(&vault)
        .args(["project", "new", "--slug", SLUG, "--title", "Audit Test"])
        .stdin(Stdio::null())
        .output()
        .expect("clipnic project new");
    assert!(created.status.success(), "{}", explain(&created));
    fs::create_dir_all(project.join("work/fake")).expect("mkdir");
    let cards = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault/Stations");
    fs::create_dir_all(vault.join("Stations")).expect("mkdir");
    for entry in fs::read_dir(&cards).expect("studio-vault/Stations").flatten() {
        fs::copy(entry.path(), vault.join("Stations").join(entry.file_name())).expect("copy card");
    }
    fs::write(project.join("work/STYLE.md"), "Palette: ink black on paper.\n").expect("style");
    if with_sound {
        fs::write(project.join("work/SOUND.md"), "One low drone.\n").expect("sound");
    }

    let mut sb = HybridStoryboard::starter_hybrid_template("Audit Test");
    let template = sb.shots[2].clone();
    sb.width = 320;
    sb.height = 180;
    sb.fps = 30;
    sb.shots = shots
        .iter()
        .enumerate()
        .map(|(i, (id, ms))| {
            let mut s = template.clone();
            (*id).clone_into(&mut s.shot_id);
            s.title = format!("Beat {}", i + 1);
            s.duration_ms = *ms;
            s.engine = if i % 2 == 0 {
                VideoEngineKind::HuashuMotion
            } else {
                VideoEngineKind::Remotion21st
            };
            s.carrier = VisualCarrierKind::MixedMediaCutaway;
            s.carrier_source_path = None;
            s.optics.camera_motion = CameraMotionPreset::LockedTripod;
            s.optics.mixed_media_pass = MixedMediaPass::KineticTypeOverlay;
            s.alpha_overlay_engine = None;
            s.alpha_overlay_path = None;
            s.sfx_cue = None;
            s.caption_text = None;
            s.direction = Some(format!("Beat {} draws one ink line.", i + 1));
            s
        })
        .collect();
    fs::write(
        project.join("work/storyboard.json"),
        serde_json::to_string_pretty(&sb).expect("json"),
    )
    .expect("storyboard");

    let fake = tmp.path().join("bin/agy");
    fs::create_dir_all(fake.parent().expect("parent")).expect("mkdir");
    fs::write(&fake, FAKE_ENGINE).expect("fake");
    fs::set_permissions(&fake, fs::Permissions::from_mode(0o755)).expect("chmod");
    Fixture {
        tmp,
        vault,
        project,
        fake,
    }
}

impl Fixture {
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_clipnic"));
        cmd.arg("--vault")
            .arg(&self.vault)
            .arg("--json")
            .arg("produce")
            .args(args)
            .env("CLIPNIC_AGY_BIN", &self.fake)
            .env_remove("CLIPNIC_VAULT")
            .stdin(Stdio::null());
        cmd
    }

    fn run(&self, args: &[&str]) -> (Output, Value) {
        let mut full = vec!["run", "--slug", SLUG];
        full.extend_from_slice(args);
        let out = self.command(&full).output().expect("spawn clipnic");
        let stdout = String::from_utf8_lossy(&out.stdout);
        let json = stdout
            .lines()
            .last()
            .and_then(|l| serde_json::from_str(l).ok())
            .unwrap_or(Value::Null);
        (out, json)
    }

    fn spawn_run(&self, args: &[&str]) -> Child {
        let mut full = vec!["run", "--slug", SLUG];
        full.extend_from_slice(args);
        self.command(&full)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn clipnic")
    }

    fn mode(&self, shot: &str, mode: &str) {
        fs::write(self.project.join(format!("work/fake/{shot}.mode")), mode).expect("mode");
    }

    fn production(&self) -> Value {
        let raw = fs::read_to_string(self.project.join("work/production.json")).expect("read");
        serde_json::from_str(&raw).expect("production json")
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.project.join("work/fake/calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }
}

fn unit<'a>(prod: &'a Value, id: &str) -> &'a Value {
    prod["units"]
        .as_array()
        .expect("units")
        .iter()
        .find(|u| u["id"] == id)
        .unwrap_or_else(|| panic!("unit {id} missing"))
}

fn explain(out: &Output) -> String {
    format!(
        "status {:?}\nstdout:\n{}\nstderr:\n{}",
        out.status,
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

fn pid_alive(pid: i32) -> bool {
    match fs::read_to_string(format!("/proc/{pid}/stat")) {
        Ok(stat) => !stat
            .rsplit(')')
            .next()
            .is_some_and(|rest| rest.trim_start().starts_with('Z')),
        Err(_) => false,
    }
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let t = Instant::now();
    while t.elapsed() < timeout {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    pred()
}

fn read_pid(path: &Path) -> Option<i32> {
    fs::read_to_string(path).ok()?.trim().parse().ok()
}

fn wait_for_hanging_agents(fx: &Fixture, shots: &[&str]) -> Vec<i32> {
    let mut pids = Vec::new();
    for shot in shots {
        let dir = fx.project.join(format!("work/shots/{shot}"));
        assert!(
            wait_until(Duration::from_secs(15), || dir.join("child.pid").exists()),
            "{shot} agent did not start"
        );
        pids.push(read_pid(&dir.join("agent.pid")).expect("agent pid"));
        pids.push(read_pid(&dir.join("child.pid")).expect("child pid"));
    }
    pids
}

fn kill_pids(pids: &[i32]) {
    for &p in pids {
        unsafe {
            libc::kill(p, libc::SIGKILL);
        }
    }
}

fn lock_is_free(project: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(file) = fs::File::open(project.join("work/produce.lock")) else {
        return true;
    };
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

/// C2-S2: SIGTERM and SIGHUP behave like cancel: children stopped, state on disk is cancelled.
#[test]
fn sigterm_and_sighup_cancel_cleanly_and_stop_children() {
    for (name, sig) in [("SIGTERM", libc::SIGTERM), ("SIGHUP", libc::SIGHUP)] {
        let fx = fixture(&[("shot-01", 1000)], false);
        fx.mode("shot-01", "hang");
        let mut child = fx.spawn_run(&["--no-check"]);
        let pids = wait_for_hanging_agents(&fx, &["shot-01"]);
        assert!(
            wait_until(Duration::from_secs(5), || {
                unit(&fx.production(), "shot-01")["process"]["pgid"].is_u64()
            }),
            "{name}: pgid recorded"
        );

        let vh_pid = i32::try_from(child.id()).expect("pid");
        unsafe {
            libc::kill(vh_pid, sig);
        }
        assert!(
            wait_until(Duration::from_secs(10), || {
                child.try_wait().ok().flatten().is_some()
            }),
            "{name}: clipnic did not exit"
        );

        let children_dead =
            wait_until(Duration::from_secs(3), || pids.iter().all(|p| !pid_alive(*p)));
        let disk_state = fx.production()["state"].as_str().unwrap_or("").to_owned();
        if !children_dead {
            kill_pids(&pids);
        }
        assert!(children_dead, "{name}: child agents were orphaned: {pids:?}");
        assert_eq!(disk_state, "cancelled", "{name}: production.json must be cancelled");

        let status = fx.command(&["status", "--slug", SLUG]).output().expect("status");
        let status_json: Value = serde_json::from_slice(&status.stdout).expect("status json");
        assert_eq!(status_json["state"], "cancelled", "{name}: status state");
        assert_eq!(status_json["alive"], false, "{name}: status alive");
        assert!(lock_is_free(&fx.project), "{name}: lock must be free");
    }
}

/// C2-M2: cancel after a dead owner whose children already exited cleans up state and reports ok=true;
/// a subsequent cancel reports ok=false.
#[test]
fn cancel_after_dead_owner_with_exited_children_cleans_up_and_reports_ok() {
    let fx = fixture(&[("shot-01", 1000)], false);
    fx.mode("shot-01", "hang");
    let mut child = fx.spawn_run(&["--no-check"]);
    let pids = wait_for_hanging_agents(&fx, &["shot-01"]);
    assert!(wait_until(Duration::from_secs(5), || {
        unit(&fx.production(), "shot-01")["process"]["pgid"].is_u64()
    }));

    // SIGKILL clipnic, then kill the orphaned child before calling cancel.
    let _ = child.kill();
    let _ = child.wait();
    kill_pids(&pids);
    assert!(wait_until(Duration::from_secs(3), || pids.iter().all(|p| !pid_alive(*p))));
    assert_eq!(fx.production()["state"], "producing");

    let cancel = fx.command(&["cancel", "--slug", SLUG]).output().expect("cancel");
    let cancel_json: Value = serde_json::from_slice(&cancel.stdout).expect("cancel json");
    let after_state = fx.production()["state"].as_str().unwrap_or("").to_owned();
    assert!(cancel.status.success(), "{}", explain(&cancel));
    assert_eq!(after_state, "cancelled", "production.json was mutated to cancelled");
    assert_eq!(cancel_json["ok"], true, "cancel must report ok=true when it cleans up stale state");
    assert_eq!(cancel_json["cancel_requested"], true);

    // Calling cancel again when nothing is live or stale reports ok=false.
    let second_cancel = fx.command(&["cancel", "--slug", SLUG]).output().expect("cancel 2");
    let second_json: Value = serde_json::from_slice(&second_cancel.stdout).expect("cancel 2 json");
    assert!(!second_cancel.status.success());
    assert_eq!(second_json["ok"], false);
}

/// Restart after SIGKILL and after cancel reuses completed shots (cached) and finishes.
#[test]
fn restart_after_kill_and_cancel_reuses_completed_shots() {
    for mode in ["sigkill", "cancel"] {
        let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
        fx.mode("shot-02", "hang");
        let mut child = fx.spawn_run(&["--jobs", "2", "--no-check"]);
        let pids = wait_for_hanging_agents(&fx, &["shot-02"]);
        assert!(
            wait_until(Duration::from_secs(15), || {
                let p = fx.production();
                unit(&p, "shot-01")["state"] == "ok" && unit(&p, "shot-02")["process"]["pgid"].is_u64()
            }),
            "shot-01 ok and shot-02 running: {}",
            fx.production()
        );
        if mode == "sigkill" {
            let _ = child.kill();
            let _ = child.wait();
        } else {
            let c = fx.command(&["cancel", "--slug", SLUG]).output().expect("cancel");
            assert!(c.status.success(), "{}", explain(&c));
            assert!(wait_until(Duration::from_secs(10), || child.try_wait().ok().flatten().is_some()));
        }

        // Now remove hang mode and restart.
        fs::remove_file(fx.project.join("work/fake/shot-02.mode")).expect("rm mode");
        let (out, json) = fx.run(&["--jobs", "2", "--no-check"]);
        if !wait_until(Duration::from_secs(3), || pids.iter().all(|p| !pid_alive(*p))) {
            kill_pids(&pids);
        }
        assert!(out.status.success(), "{mode}: {}", explain(&out));
        assert_eq!(json["state"], "done", "{mode}: {json}");
        let prod = fx.production();
        assert_eq!(unit(&prod, "shot-01")["state"], "cached", "{mode}: shot-01 reused");
        assert_eq!(unit(&prod, "shot-02")["state"], "ok", "{mode}: shot-02 completed");
        let shot1_calls = fx.calls().iter().filter(|c| *c == "shot shot-01").count();
        assert_eq!(shot1_calls, 1, "{mode}: shot-01 must not run a second time");
        assert!(lock_is_free(&fx.project));
    }
}

/// Two concurrent `clipnic produce run` invocations: exactly one wins, other gets `AlreadyRunning`.
#[test]
fn two_concurrent_runs_enforce_lock() {
    let fx = fixture(&[("shot-01", 1000)], false);
    fs::write(fx.project.join("work/fake/sleep"), "1").expect("sleep");

    let c1 = fx.spawn_run(&["--no-check"]);
    let c2 = fx.spawn_run(&["--no-check"]);
    let o1 = c1.wait_with_output().expect("wait c1");
    let o2 = c2.wait_with_output().expect("wait c2");

    let wins = [o1.status.success(), o2.status.success()].into_iter().filter(|b| *b).count();
    assert_eq!(wins, 1, "exactly one concurrent run must win:\nc1={}\nc2={}", explain(&o1), explain(&o2));
    let loser = if o1.status.success() { &o2 } else { &o1 };
    let loser_out = String::from_utf8_lossy(&loser.stdout);
    assert!(loser_out.contains("already running"), "loser output: {loser_out}");
    assert_eq!(fx.production()["state"], "done");
    assert!(lock_is_free(&fx.project));
}

/// C2-S4: Second `clipnic produce start` while a production is live fails without touching `work/produce.log`.
#[test]
fn second_start_never_touches_live_produce_log() {
    let fx = fixture(&[("shot-01", 1000)], false);
    fx.mode("shot-01", "hang");

    let first = fx.command(&["start", "--slug", SLUG, "--no-check"]).output().expect("start 1");
    assert!(first.status.success(), "{}", explain(&first));
    let first_json: Value = serde_json::from_slice(&first.stdout).expect("start 1 json");
    let live_pid = i32::try_from(first_json["pid"].as_u64().expect("pid")).expect("pid");
    let agent_pids = wait_for_hanging_agents(&fx, &["shot-01"]);

    let log_path = fx.project.join("work/produce.log");
    assert!(
        wait_until(Duration::from_secs(5), || {
            fs::read_to_string(&log_path).unwrap_or_default().contains("[produce] shot-01 running")
        }),
        "first log should contain running line: {:?}",
        fs::read_to_string(&log_path)
    );
    let log_before = fs::read_to_string(&log_path).expect("log before");

    // Now invoke a second `clipnic produce start` while the first is still running.
    let second = fx.command(&["start", "--slug", SLUG, "--no-check"]).output().expect("start 2");
    let log_after = fs::read_to_string(&log_path).expect("log after");

    // Cleanup live production cleanly.
    let _ = fx.command(&["cancel", "--slug", SLUG]).output();
    if !wait_until(Duration::from_secs(5), || !pid_alive(live_pid)) {
        unsafe { libc::kill(live_pid, libc::SIGKILL); }
    }
    if !wait_until(Duration::from_secs(3), || agent_pids.iter().all(|p| !pid_alive(*p))) {
        kill_pids(&agent_pids);
    }

    assert!(!second.status.success(), "second start must fail");
    let second_stdout = String::from_utf8_lossy(&second.stdout);
    assert!(
        second_stdout.contains("already running"),
        "second start must report already running: {second_stdout}"
    );
    assert!(
        log_after.starts_with(&log_before) && !log_after.contains("already running"),
        "second start must never truncate or overwrite work/produce.log\nbefore={log_before:?}\nafter={log_after:?}"
    );
}

/// A shot failing twice stops at attempt 2, records both runs, and skips assembly.
#[test]
fn shot_failing_twice_records_both_attempts_and_fails_run() {
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fx.mode("shot-02", "always_fail");
    let (out, json) = fx.run(&["--no-check"]);
    assert!(!out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "failed", "{json}");
    let err = json["error"].as_str().unwrap_or("");
    assert!(err.contains("1 unit(s) failed after retry") && err.contains("shot-02") && err.contains("ALWAYS_FAIL_99"), "{err}");

    let prod = fx.production();
    let u2 = unit(&prod, "shot-02");
    assert_eq!(u2["state"], "failed");
    assert_eq!(u2["attempt"], 2);
    let runs = u2["runs"].as_array().expect("runs");
    assert_eq!(runs.len(), 2);
    assert_eq!(runs[0]["attempt"], 1);
    assert_eq!(runs[0]["outcome"], "failed");
    assert_eq!(runs[1]["attempt"], 2);
    assert_eq!(runs[1]["outcome"], "failed");
    let prompt = fs::read_to_string(fx.project.join("work/shots/shot-02/prompt-2.txt"))
        .expect("retry prompt");
    assert!(
        prompt.contains("agent reported failure: ALWAYS_FAIL_99"),
        "{prompt}"
    );
    assert_eq!(unit(&prod, "shot-01")["state"], "ok");
    assert!(prod["output"].is_null());
    assert!(lock_is_free(&fx.project));
}

/// Full disk simulation via `ulimit -f` (EFBIG with SIGXFSZ ignored).
#[test]
fn full_disk_ulimit_f_preserves_existing_production_json() {
    let fx = fixture(&[("shot-01", 1000)], false);
    // First create a valid production.json so we can verify it is not truncated/corrupted.
    let (ok_out, _) = fx.run(&["--no-check"]);
    assert!(ok_out.status.success(), "{}", explain(&ok_out));
    let before_bytes = fs::read(fx.project.join("work/production.json")).expect("before");
    assert!(before_bytes.len() > 512, "production.json is > 512 bytes ({} bytes)", before_bytes.len());

    // 6a: Run under ulimit -f 0 (0 bytes) with SIGXFSZ ignored so the very first write fails with EFBIG.
    let clipnic = env!("CARGO_BIN_EXE_clipnic");
    let out0 = Command::new("bash")
        .arg("-c")
        .arg("trap '' XFSZ; ulimit -f 0; exec \"$1\" --vault \"$2\" --json produce run --slug \"$3\" --no-check --only shot-01")
        .arg("--")
        .arg(clipnic)
        .arg(&fx.vault)
        .arg(SLUG)
        .env("CLIPNIC_AGY_BIN", &fx.fake)
        .env_remove("CLIPNIC_VAULT")
        .stdin(Stdio::null())
        .output()
        .expect("ulimit 0 run");
    let after0_bytes = fs::read(fx.project.join("work/production.json")).expect("after 0");
    let tmp0: Vec<String> = fs::read_dir(fx.project.join("work"))
        .expect("ls work")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            Path::new(n)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
        })
        .collect();
    assert!(!out0.status.success());
    assert_eq!(before_bytes, after0_bytes, "existing production.json must remain byte-for-byte intact");
    assert!(tmp0.is_empty(), "no .tmp files left behind: {tmp0:?}");

    // 6b: Run under ulimit -f 1 (1024 bytes on Linux bash) so initial write (~900 B) succeeds
    // and mid-run update fails with EFBIG when runs[] pushes production.json > 1024 B.
    let out1 = Command::new("bash")
        .arg("-c")
        .arg("trap '' XFSZ; ulimit -f 1; exec \"$1\" --vault \"$2\" --json produce run --slug \"$3\" --no-check --only shot-01")
        .arg("--")
        .arg(clipnic)
        .arg(&fx.vault)
        .arg(SLUG)
        .env("CLIPNIC_AGY_BIN", &fx.fake)
        .env_remove("CLIPNIC_VAULT")
        .stdin(Stdio::null())
        .output()
        .expect("ulimit 1 run");

    let after1_raw = fs::read_to_string(fx.project.join("work/production.json")).expect("after 1");
    let after1_json: Value = serde_json::from_str(&after1_raw).expect("after 1 must be valid JSON");
    let tmp1: Vec<String> = fs::read_dir(fx.project.join("work"))
        .expect("ls work")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| {
            Path::new(n)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("tmp"))
        })
        .collect();
    assert!(!out1.status.success());
    assert!(tmp1.is_empty(), "no .tmp files left behind: {tmp1:?}");
    assert!(String::from_utf8_lossy(&out1.stdout).contains("could not write work/production.json"));
    assert_eq!(after1_json["state"], "producing", "on-disk file stays at last valid snapshot when final write fails");

    // 6c: Mid-run full disk during clip/render: ulimit -f 64 (64 KB) allows production.json to write,
    // but blocks clip.mp4 / render output.
    let fx2 = fixture(&[("shot-01", 1000)], false);
    let out2 = Command::new("bash")
        .arg("-c")
        .arg("trap '' XFSZ; ulimit -f 64; exec \"$1\" --vault \"$2\" --json produce run --slug \"$3\" --no-check")
        .arg("--")
        .arg(clipnic)
        .arg(&fx2.vault)
        .arg(SLUG)
        .env("CLIPNIC_AGY_BIN", &fx2.fake)
        .env_remove("CLIPNIC_VAULT")
        .stdin(Stdio::null())
        .output()
        .expect("ulimit mid run");
    let prod2_raw = fs::read_to_string(fx2.project.join("work/production.json")).expect("prod2");
    let prod2: Value = serde_json::from_str(&prod2_raw).expect("prod2 must remain valid JSON");
    assert!(!out2.status.success(), "render/clip write must fail under 64 KB limit");
    assert_eq!(prod2["state"], "failed");
    assert!(lock_is_free(&fx2.project));
}

/// C2-M1: Missing agent binary -> `EnvBroken`; explicit non-existent `CLIPNIC_AGY_BIN` must NOT
/// silently fall back to PATH.
#[test]
fn missing_agent_and_explicit_override_does_not_fall_back() {
    // 7a: Truly missing binary (isolated empty HOME and PATH without agy).
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    let empty_home = fx.tmp.path().join("empty_home");
    fs::create_dir_all(&empty_home).expect("mkdir");
    let out = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .arg("--vault")
        .arg(&fx.vault)
        .arg("--json")
        .args(["produce", "run", "--slug", SLUG, "--jobs", "1", "--no-check"])
        .env_remove("CLIPNIC_AGY_BIN")
        .env_remove("CLIPNIC_VAULT")
        .env("HOME", &empty_home)
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::null())
        .output()
        .expect("missing bin run");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let json: Value = stdout.lines().last().and_then(|l| serde_json::from_str(l).ok()).unwrap_or(Value::Null);
    assert!(!out.status.success());
    assert_eq!(json["state"], "env_broken", "{json}");
    assert!(json["error"].as_str().unwrap_or("").contains("could not start agy"));
    let prod = fx.production();
    assert_eq!(unit(&prod, "shot-01")["state"], "env_broken");
    assert_eq!(unit(&prod, "shot-02")["state"], "cancelled");

    // 7b: Explicit CLIPNIC_AGY_BIN pointing to a nonexistent path must fail with env_broken
    // instead of falling back to PATH.
    let fx2 = fixture(&[("shot-01", 1000)], false);
    let fallback_bin_dir = fx2.fake.parent().expect("bin dir");
    let path_with_fallback = format!("{}:/usr/bin:/bin", fallback_bin_dir.display());
    let out2 = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .arg("--vault")
        .arg(&fx2.vault)
        .arg("--json")
        .args(["produce", "run", "--slug", SLUG, "--no-check"])
        .env("CLIPNIC_AGY_BIN", "/nonexistent/definitely/missing/agy")
        .env_remove("CLIPNIC_VAULT")
        .env("HOME", &empty_home)
        .env("PATH", &path_with_fallback)
        .stdin(Stdio::null())
        .output()
        .expect("fallback run");
    let stdout2 = String::from_utf8_lossy(&out2.stdout);
    let json2: Value = stdout2.lines().last().and_then(|l| serde_json::from_str(l).ok()).unwrap_or(Value::Null);
    assert!(!out2.status.success(), "nonexistent explicit override must fail: {stdout2}");
    assert_eq!(json2["state"], "env_broken", "{json2}");
    assert!(fx2.calls().is_empty(), "must not fall back to PATH binary: {:?}", fx2.calls());
}

/// C2-S3: Wrong clip/sound files are rejected with clear retry reasons, while sound files the
/// assembler can safely pad, trim or resample are accepted and noted.
#[test]
fn wrong_files_and_bad_sound_rejected_while_recoverable_sound_is_noted() {
    let cases = [
        ("empty_clip", "clip does not decode"),
        ("corrupt_clip", "clip does not decode"),
        ("wrong_dims", "size is 640x360, expected 320x180"),
        ("wrong_fps", "frame rate is 24.000, expected 30"),
        ("audio_only_clip", "clip has no video stream"),
        ("dir_as_clip", "is not a regular file"),
        ("missing_clip", "does not exist"),
    ];
    for (mode, expected_err) in cases {
        let fx = fixture(&[("shot-01", 1000)], false);
        fx.mode("shot-01", mode);
        let (out, json) = fx.run(&["--no-check"]);
        assert!(!out.status.success(), "{mode} must fail: {}", explain(&out));
        assert_eq!(json["state"], "failed", "{mode}: {json}");
        let err = unit(&fx.production(), "shot-01")["error"].as_str().unwrap_or("").to_owned();
        assert!(err.contains(expected_err), "{mode}: expected '{expected_err}' in '{err}'");
    }

    // Sound empty, video-only, and far too long are rejected:
    for (mode, expected_err) in [
        ("empty_sound", "audio does not decode"),
        ("video_as_sound", "file has no audio stream"),
        ("sound_too_long", "duration is"),
    ] {
        let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], true);
        fx.mode("_sound", mode);
        let (out, json) = fx.run(&["--no-check"]);
        assert!(!out.status.success(), "{mode} must fail");
        assert_eq!(json["state"], "failed", "{mode}: {json}");
        let err = unit(&fx.production(), "_sound")["error"].as_str().unwrap_or("").to_owned();
        assert!(err.contains(expected_err), "{mode}: expected '{expected_err}' in '{err}'");
    }

    // 0.1s 8kHz mono mix.wav for a 2.0s film is rejected with duration, sample rate and channel
    // reasons, and those reasons are sent to the retry prompt.
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], true);
    fx.mode("_sound", "short_mono_sound");
    let (out, json) = fx.run(&["--no-check"]);
    assert!(!out.status.success(), "short_mono_sound must fail: {json}");
    assert_eq!(json["state"], "failed", "{json}");
    let err = unit(&fx.production(), "_sound")["error"].as_str().unwrap_or("").to_owned();
    assert!(err.contains("duration is"), "missing duration reason: {err}");
    assert!(err.contains("sample rate is 8000"), "missing sample rate reason: {err}");
    assert!(err.contains("channels is 1"), "missing channels reason: {err}");
    let prompt2 = fs::read_to_string(fx.project.join("work/shots/_sound/prompt-2.txt")).expect("prompt-2");
    assert!(
        prompt2.contains("sample rate is 8000") && prompt2.contains("channels is 1"),
        "retry prompt must carry the sound check reasons: {prompt2}"
    );

    // 44.1 kHz stereo slightly long (2.5s for 2.0s film): assembler can resample and trim, so it
    // is accepted and noted.
    let fx_ok = fixture(&[("shot-01", 1000), ("shot-02", 1000)], true);
    fx_ok.mode("_sound", "sound_44k_slightly_long");
    let (out_ok, json_ok) = fx_ok.run(&["--no-check"]);
    assert!(out_ok.status.success(), "{}", explain(&out_ok));
    assert_eq!(json_ok["state"], "done", "{json_ok}");
    let notes: Vec<String> = unit(&fx_ok.production(), "_sound")["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let joined = notes.join(" | ");
    assert!(joined.contains("44100 Hz") && joined.contains("resample"), "expected resample note: {joined}");
    assert!(joined.contains("trim"), "expected trim note: {joined}");

    // 48 kHz stereo slightly short (9.5s for 10.0s film): assembler pads silence, accepted + noted.
    let fx_pad = fixture(&[("shot-01", 5000), ("shot-02", 5000)], true);
    fx_pad.mode("_sound", "sound_slightly_short");
    let (out_pad, json_pad) = fx_pad.run(&["--no-check"]);
    assert!(out_pad.status.success(), "{}", explain(&out_pad));
    assert_eq!(json_pad["state"], "done", "{json_pad}");
    let pad_notes: Vec<String> = unit(&fx_pad.production(), "_sound")["notes"]
        .as_array()
        .expect("notes")
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect();
    let pad_joined = pad_notes.join(" | ");
    assert!(pad_joined.contains("pad"), "expected pad note: {pad_joined}");
}

/// C2-S1: Hanging agent times out, stops its whole process group, and retries cleanly.
#[test]
fn hanging_agent_times_out_kills_process_group_and_retries() {
    let fx = fixture(&[("shot-01", 1000)], false);
    fx.mode("shot-01", "hang_once");
    let (out, json) = fx.run(&["--unit-timeout-secs", "2", "--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done", "{json}");

    let prod = fx.production();
    let u = unit(&prod, "shot-01");
    assert_eq!(u["state"], "ok");
    let runs = u["runs"].as_array().expect("runs");
    assert_eq!(runs.len(), 2, "must retry after timeout: {runs:?}");
    assert_eq!(runs[0]["outcome"], "failed");
    let err1 = runs[0]["error"].as_str().unwrap_or("");
    assert!(
        err1.contains("timed out") && err1.contains("2 s"),
        "expected plain timeout message, got: {err1}"
    );
    assert_eq!(runs[1]["outcome"], "ok");

    let dir = fx.project.join("work/shots/shot-01");
    let agent_pid = read_pid(&dir.join("agent.pid")).expect("agent pid");
    let child_pid = read_pid(&dir.join("child.pid")).expect("child pid");
    assert!(
        wait_until(Duration::from_secs(3), || !pid_alive(agent_pid) && !pid_alive(child_pid)),
        "timed-out process group must be dead (agent={agent_pid}, child={child_pid})"
    );
    let prompt2 = fs::read_to_string(dir.join("prompt-2.txt")).expect("prompt-2");
    assert!(
        prompt2.contains("timed out"),
        "retry prompt must include timeout reason: {prompt2}"
    );
}

#[test]
fn idle_agent_times_out_once_and_stops_process_group() {
    let fx = fixture(&[("shot-01", 1000)], false);
    fx.mode("shot-01", "idle");
    let (out, json) = fx.run(&["--unit-timeout-secs", "1", "--no-check"]);
    assert!(!out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "failed", "{json}");
    let err = json["error"].as_str().unwrap_or("");
    assert!(
        err.contains("shot-01: agent timed out after 1 s") && !err.contains("after retry"),
        "{err}"
    );
    let prod = fx.production();
    let u = unit(&prod, "shot-01");
    assert_eq!(u["state"], "failed");
    assert_eq!(u["attempt"], 1);
    assert_eq!(u["runs"].as_array().expect("runs").len(), 1);
    let dir = fx.project.join("work/fake");
    let agent = read_pid(&dir.join("agent-1.pid")).expect("agent pid");
    let child = read_pid(&dir.join("child-1.pid")).expect("child pid");
    assert!(
        wait_until(Duration::from_secs(3), || !pid_alive(agent) && !pid_alive(child)),
        "idle process group must be dead (agent={agent}, child={child})"
    );
    assert!(lock_is_free(&fx.project));
}

/// C2-M3: `clipnic produce cancel` interrupts a slow ffmpeg render in `assemble_and_render` promptly
/// instead of waiting for ffmpeg to finish.
#[test]
fn cancel_interrupts_render_ffmpeg_promptly() {
    let fx = fixture(&[("shot-01", 1000)], false);
    let real_ffmpeg = String::from_utf8(
        Command::new("which")
            .arg("ffmpeg")
            .stdin(Stdio::null())
            .output()
            .expect("which ffmpeg")
            .stdout,
    )
    .expect("utf8")
    .trim()
    .to_owned();
    assert!(!real_ffmpeg.is_empty(), "ffmpeg must be installed");

    let wrap_dir = fx.tmp.path().join("wrap_bin");
    fs::create_dir_all(&wrap_dir).expect("mkdir wrap_bin");
    let pid_file = fx.project.join("work/fake/render_ffmpeg.pid");
    let wrapper = format!(
        "#!/usr/bin/env bash\nfor a in \"$@\"; do\n  case \"$a\" in\n    *.vh-stage-tl-*)\n      echo $$ > \"{}\"\n      exec python3 -c \"import time; time.sleep(60)\" \"$0\" \"$@\"\n      ;;\n  esac\ndone\nexec \"{}\" \"$@\"\n",
        pid_file.display(),
        real_ffmpeg
    );
    let wrap_ffmpeg = wrap_dir.join("ffmpeg");
    fs::write(&wrap_ffmpeg, wrapper).expect("write wrapper");
    fs::set_permissions(&wrap_ffmpeg, fs::Permissions::from_mode(0o755)).expect("chmod");

    let orig_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned());
    let wrapped_path = format!("{}:{orig_path}", wrap_dir.display());
    let mut child = fx
        .command(&["run", "--slug", SLUG, "--no-check"])
        .env("PATH", &wrapped_path)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn clipnic");

    assert!(
        wait_until(Duration::from_secs(15), || pid_file.exists()),
        "render ffmpeg wrapper did not start"
    );
    let ffmpeg_pid = read_pid(&pid_file).expect("render ffmpeg pid");

    let cancel = fx.command(&["cancel", "--slug", SLUG]).output().expect("cancel");
    assert!(cancel.status.success(), "{}", explain(&cancel));

    let exited = wait_until(Duration::from_secs(5), || {
        child.try_wait().ok().flatten().is_some()
    });
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    let ffmpeg_dead = wait_until(Duration::from_secs(2), || !pid_alive(ffmpeg_pid));
    if !ffmpeg_dead {
        kill_pids(&[ffmpeg_pid]);
    }
    assert!(
        exited,
        "clipnic produce run did not exit promptly when cancelled during render"
    );
    assert!(
        ffmpeg_dead,
        "render ffmpeg pid {ffmpeg_pid} was left alive after cancel"
    );
    assert_eq!(fx.production()["state"], "cancelled");
    assert!(lock_is_free(&fx.project));
}

#[test]
fn cancel_preserves_sibling_export() {
    // Isolate the fake engine and PATH from other tests. Both exports must run
    // in the same process, as they do in the desktop app.
    if let Some(root) = std::env::var_os("CLIPNIC_TEST_SIBLING_CANCEL_ROOT") {
        let vault = PathBuf::from(root);
        let project = vault.join("Projects/Active").join(SLUG);
        let cfg = vh_produce::ProduceConfig {
            project_dir: project.clone(),
            vault_root: vault,
            slug: SLUG.into(),
            engine: vh_core::EngineKind::parse("agy").expect("fixture"),
            model: None,
            jobs: 1,
            only: vec![],
            fixes: std::collections::BTreeMap::new(),
            out_rel: "work/out/movie.mp4".into(),
            run_check: false,
            burn_captions: false,
            ledger_path: None,
            vh_bin: None,
        };
        let handle = vh_produce::ProductionHandle::start(cfg).expect("fixture");
        assert!(wait_until(Duration::from_secs(12), || project
            .join("work/fake/render")
            .exists()));
        let sibling = project.with_file_name("audit-produce-2");
        fs::create_dir_all(&sibling).expect("fixture");
        let mut other = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-re",
                "-f",
                "lavfi",
                "-i",
                "sine",
                "-t",
                "2",
            ])
            .arg(sibling.join("other.wav"))
            .spawn()
            .expect("fixture");
        std::thread::sleep(Duration::from_millis(250));
        assert!(other.try_wait().expect("fixture").is_none());
        let now = Instant::now();
        handle.cancel();
        let state = handle.wait().state;
        let elapsed = now.elapsed();
        let status = other.wait().expect("fixture");
        assert!(elapsed < Duration::from_millis(1500), "{elapsed:?}");
        assert_eq!(state, vh_produce::ProductionState::Cancelled);
        println!("production={state:?}, sibling ffmpeg={status}");
        assert!(status.success());
        return;
    }
    let fx = fixture(&[("shot-01", 1000)], false);
    let bin = fx.fake.parent().expect("fixture");
    let real = Command::new("which")
        .arg("ffmpeg")
        .output()
        .expect("fixture");
    let wrapper = bin.join("ffmpeg");
    let script = format!(
        r#"#!/bin/bash
for a in "$@"; do
 case "$a" in *.vh-stage-tl-*)
   touch "{}/work/fake/render"
   sleep 8
   exit 1;;
 esac
done
exec "{}" "$@"
"#,
        fx.project.display(),
        String::from_utf8(real.stdout).expect("path").trim()
    );
    fs::write(&wrapper, script).expect("write render wrapper");
    fs::set_permissions(wrapper, fs::Permissions::from_mode(0o755)).expect("fixture");
    assert!(
        Command::new(std::env::current_exe().expect("fixture"))
            .args(["--exact", "cancel_preserves_sibling_export", "--nocapture"])
            .env("CLIPNIC_TEST_SIBLING_CANCEL_ROOT", &fx.vault)
            .env("CLIPNIC_AGY_BIN", &fx.fake)
            .env(
                "PATH",
                format!(
                    "{}:{}",
                    bin.display(),
                    std::env::var("PATH").expect("fixture")
                )
            )
            .status()
            .expect("run isolated test")
            .success()
    );
}

#[test]
fn cancel_during_assembly_probe_preserves_prior_work() {
    cancel_at_probe("-show_format");
}

#[test]
fn cancel_during_render_input_probe_preserves_prior_work() {
    cancel_at_probe("-show_entries");
}

#[test]
fn cancel_during_render_verification_preserves_prior_work() {
    cancel_at_probe(".vh-stage-tl-");
}

fn cancel_at_probe(argument: &str) {
    let fx = fixture(&[("shot-01", 1000)], false);
    let bin = fx.fake.parent().expect("fixture");
    let real = Command::new("which")
        .arg("ffprobe")
        .output()
        .expect("fixture");
    let wrapper = bin.join("ffprobe");
    let work = fx.project.join("work");
    let dest = work.join("out/audit-produce.mp4");
    let (first, _) = fx.run(&["--no-check"]);
    assert!(first.status.success(), "{}", explain(&first));
    let prior = fs::read(&dest).expect("fixture");
    let old = fs::read(work.join("timeline.json")).expect("fixture");
    fs::write(
        &wrapper,
        format!(
            r#"#!/bin/bash
if grep -q '"state": "assembling"' "{0}/production.json" && [[ "$*" == *"{argument}"* ]]; then
 touch "{0}/fake/probing"
 sleep 4
fi
exec "{1}" "$@"
"#,
            work.display(),
            String::from_utf8(real.stdout).expect("fixture").trim()
        ),
    )
    .expect("fixture");
    fs::set_permissions(wrapper, fs::Permissions::from_mode(0o755)).expect("fixture");
    let mut child = fx
        .command(&["run", "--slug", SLUG, "--no-check"])
        .env(
            "PATH",
            format!(
                "{}:{}",
                bin.display(),
                std::env::var("PATH").expect("fixture")
            ),
        )
        .stdout(Stdio::null())
        .spawn()
        .expect("fixture");
    let hit = wait_until(Duration::from_secs(10), || {
        work.join("fake/probing").exists()
    });

    let now = Instant::now();
    let cancel = fx
        .command(&["cancel", "--slug", SLUG])
        .output()
        .expect("fixture");
    child.wait().expect("wait for cancellation");
    assert!(cancel.status.success(), "{}", explain(&cancel));
    println!(
        "probe={hit} elapsed={:?} state={} timeline_changed={} prior_at_destination={}",
        now.elapsed(),
        fx.production()["state"],
        old != fs::read(work.join("timeline.json")).expect("fixture"),
        dest.exists()
    );
    assert!(hit && now.elapsed() < Duration::from_millis(1500));
    assert_eq!(fx.production()["state"], "cancelled");
    assert_eq!(old, fs::read(work.join("timeline.json")).expect("fixture"));
    assert_eq!(prior, fs::read(dest).expect("fixture"));
}

#[test]
fn production_without_pid_ticks_and_transcript_cut() {
    let fx = fixture(&[("shot-01", 1000)], false);
    let (old, _) = fx.run(&["--no-check"]);
    assert!(old.status.success(), "{}", explain(&old));
    let work = fx.project.join("work");
    let mut data = fx.production();
    data.as_object_mut()
        .expect("fixture")
        .remove("pid_start_ticks");
    fs::write(
        work.join("production.json"),
        serde_json::to_vec(&data).expect("fixture"),
    )
    .expect("fixture");
    let status = fx
        .command(&["status", "--slug", SLUG])
        .output()
        .expect("fixture");
    assert!(status.status.success(), "{}", explain(&status));
    let parsed: Value = serde_json::from_slice(&status.stdout).expect("production status");
    assert_eq!(parsed["production"]["state"], "done");
    let words = r#"{"words":[{"w":"So","s":0.02,"e":0.2},{"w":"um","s":0.3,"e":0.6},{"w":"here","s":0.7,"e":0.98}]}"#;
    fs::write(work.join("words.json"), words).expect("fixture");
    let result = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .arg("--vault")
        .arg(&fx.vault)
        .args([
            "--json",
            "timeline",
            "apply-cuts",
            "--slug",
            SLUG,
            "--reasons",
            "filler-word",
        ])
        .output()
        .expect("fixture");
    assert!(result.status.success(), "{}", explain(&result));
    let tl: Value = serde_json::from_slice(&fs::read(work.join("timeline.json")).expect("fixture"))
        .expect("fixture");
    assert_eq!(tl["current"]["timeline"]["captions"][0]["text"], "So here");
}

#[test]
fn cancel_during_final_check_preserves_prior_work() {
    let fx = fixture(&[("shot-01", 1000)], false);
    let (first, _) = fx.run(&["--no-check"]);
    assert!(first.status.success(), "{}", explain(&first));
    let work = fx.project.join("work");
    let dest = work.join("out/audit-produce.mp4");
    let old = fs::read(work.join("timeline.json")).expect("fixture");
    let prior = fs::read(&dest).expect("fixture");
    fs::write(
        &fx.fake,
        FAKE_ENGINE.replace(
            "echo \"check\"",
            "touch work/fake/checking; sleep 5; echo \"check\"",
        ),
    )
    .expect("fixture");
    let mut child = fx.spawn_run(&[]);
    let hit = wait_until(Duration::from_secs(12), || {
        work.join("fake/checking").exists()
    });
    let cancel = fx
        .command(&["cancel", "--slug", SLUG])
        .output()
        .expect("fixture");
    child.wait().expect("fixture");
    assert!(hit && cancel.status.success());
    let prod = fx.production();
    assert_eq!(prod["state"], "cancelled");
    assert!(
        prod["output"].is_null(),
        "cancelled output: {}",
        prod["output"]
    );
    assert_eq!(old, fs::read(work.join("timeline.json")).expect("fixture"));
    assert_eq!(prior, fs::read(dest).expect("fixture"));
    let files = fs::read_dir(work.join("out"))
        .expect("output folder")
        .count();
    assert_eq!(files, 1, "only the prior film should remain");
}
