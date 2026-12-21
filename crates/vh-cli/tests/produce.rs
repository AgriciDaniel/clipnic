//! End-to-end tests of `clipnic produce` with a fake engine executable that writes generated clips.
//! No model is called. The fake reads per-shot modes from `work/fake/<shot>.mode`.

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

const SLUG: &str = "produce-test";

/// The timing test takes this for writing so no other test loads the machine meanwhile.
static MACHINE: std::sync::RwLock<()> = std::sync::RwLock::new(());

fn shared_machine() -> std::sync::RwLockReadGuard<'static, ()> {
    MACHINE
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

const FAKE_ENGINE: &str = r#"#!/usr/bin/env bash
set -u
ctl=work/fake
mkdir -p "$ctl"
printf '%s\n' "$@" >> "$ctl/argv.log"
prompt=""
for a in "$@"; do case "$a" in -p=*) prompt="${a#-p=}";; esac; done
field() { printf '%s\n' "$prompt" | sed -n "$1" | head -1; }
kind=$(field 's/^Run kind: //p')
dir=$(field 's/^Shot folder: //p')
usage='{"event":"result","result":{"status":"OK","usage":{"input_tokens":1000,"output_tokens":50},"response":"done"}}'
if [ "$kind" = "check" ]; then
  echo "check" >> "$ctl/calls.log"
  n=$(grep -c '^check' "$ctl/calls.log")
  printf '%s' "$prompt" > "$ctl/check-prompt-$n.txt"
  f="$ctl/check-$n.json"
  if [ -f "$f" ]; then v=$(tr -d '\n' < "$f"); else v='{"verdict":"ship","summary":"Reads as one film.","shots":[]}'; fi
  v=${v//\\/\\\\}; v=${v//\"/\\\"}
  printf '{"event":"result","result":{"status":"OK","usage":{"input_tokens":2000,"output_tokens":80},"response":"%s"}}\n' "$v"
  exit 0
fi
id=${dir##*/}
echo "$kind $id" >> "$ctl/calls.log"
mkdir -p "$dir"
n=$(( $(cat "$ctl/$id.attempts" 2>/dev/null || echo 0) + 1 ))
echo "$n" > "$ctl/$id.attempts"
printf '%s' "$prompt" > "$dir/prompt-$n.txt"
mode=""; [ -f "$ctl/$id.mode" ] && mode=$(cat "$ctl/$id.mode")
dur=$(field 's/^- Duration: \([0-9]*\) ms.*/\1/p')
size=$(field 's/^- Size: \([0-9]*x[0-9]*\),.*/\1/p')
fps=$(field 's/.*frame rate: \([0-9]*\) fps.*/\1/p')
[ -f "$ctl/sleep" ] && sleep "$(cat "$ctl/sleep")"
make_clip() { if [ -f "$ctl/clip-$1.mp4" ]; then cp "$ctl/clip-$1.mp4" "$2"; return; fi; ffmpeg -nostdin -v error -y -f lavfi -i "testsrc2=size=$size:rate=$fps" -t "$(awk "BEGIN{printf \"%.3f\", $1/1000}")" -vf "drawbox=c=black:t=fill:enable='lt(t,${dark:-0})'" -pix_fmt yuv420p -c:v libx264 -preset ultrafast "$2"; }
case "$mode" in
  detached)
    setsid bash -c '
      echo $$ > "$1/agent.pid"
      sleep 60 &
      echo $! > "$1/child.pid"
      wait
    ' _ "$dir" &
    wait
    exit 0;;
  hang)
    echo $$ > "$dir/agent.pid"
    sleep 300 &
    echo $! > "$dir/child.pid"
    wait
    exit 0;;
  env_broken)
    echo '{"status":"env_broken","notes":"ffmpeg is missing"}' > "$dir/result.json"; echo "$usage"; exit 0;;
  fail_once)
    if [ "$n" -eq 1 ]; then echo '{"status":"failed","notes":"renderer crashed: FAKE_ERROR_42"}' > "$dir/result.json"; echo "$usage"; exit 0; fi;;
  wrong_duration)
    dur=$((dur + 700));;
  dark_open)
    dark=0.3;;
  ok_exit1)
    make_clip "$dur" "$dir/clip.mp4"
    echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"\"}" > "$dir/result.json"
    echo "$usage"; exit 1;;
  no_result)
    echo "$usage"; exit 3;;
  symlink)
    make_clip "$dur" work/outside.mp4
    ln -sf ../../outside.mp4 "$dir/clip.mp4"
    echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"\"}" > "$dir/result.json"; echo "$usage"; exit 0;;
  escape)
    make_clip "$dur" work/outside2.mp4
    echo '{"status":"ok","clip":"work/outside2.mp4","overlay":null,"notes":""}' > "$dir/result.json"; echo "$usage"; exit 0;;
esac
if [ "$kind" = "sound" ]; then
  secs=$(field 's/.* and runs \([0-9.]*\) s\..*/\1/p')
  ffmpeg -nostdin -v error -y -f lavfi -i "sine=frequency=440:duration=$secs" -ac 2 -ar 48000 "$dir/mix.wav"
  echo "{\"status\":\"ok\",\"audio\":\"$dir/mix.wav\",\"notes\":\"fake\"}" > "$dir/result.json"
else
  make_clip "$dur" "$dir/clip.mp4"
  echo "{\"status\":\"ok\",\"clip\":\"$dir/clip.mp4\",\"overlay\":null,\"notes\":\"fake\"}" > "$dir/result.json"
fi
echo "$usage"
"#;

struct Fixture {
    _tmp: tempfile::TempDir,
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
        .args(["project", "new", "--slug", SLUG, "--title", "Produce Test"])
        .stdin(Stdio::null())
        .output()
        .expect("clipnic project new");
    assert!(created.status.success(), "{}", explain(&created));
    fs::create_dir_all(project.join("work/fake")).expect("mkdir");
    // The real station cards from this repository.
    let cards = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../studio-vault/Stations");
    fs::create_dir_all(vault.join("Stations")).expect("mkdir");
    for entry in fs::read_dir(&cards)
        .expect("studio-vault/Stations")
        .flatten()
    {
        fs::copy(entry.path(), vault.join("Stations").join(entry.file_name())).expect("copy card");
    }
    fs::write(
        project.join("work/STYLE.md"),
        "Palette: ink black on paper. STYLE_MARKER\n",
    )
    .expect("style");
    if with_sound {
        fs::write(
            project.join("work/SOUND.md"),
            "One low drone. SOUND_MARKER\n",
        )
        .expect("sound");
    }

    let mut sb = HybridStoryboard::starter_hybrid_template("Produce Test");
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
        _tmp: tmp,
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

    fn prompt(&self, shot: &str, n: u32) -> String {
        let dir = self.project.join(format!("work/shots/{shot}"));
        fs::read_to_string(dir.join(format!("prompt-{n}.txt"))).unwrap_or_else(|e| {
            let listing: Vec<String> = fs::read_dir(&dir)
                .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
                .unwrap_or_default();
            let attempts = fs::read_to_string(self.project.join(format!("work/fake/{shot}.attempts")))
                .unwrap_or_default();
            panic!(
                "prompt-{n}.txt of {shot}: {e}; folder {listing:?}; attempts file {attempts:?}; calls {:?}; production {}",
                self.calls(),
                fs::read_to_string(self.project.join("work/production.json")).unwrap_or_default()
            )
        })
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
    // A zombie still answers signal 0; read its state from /proc instead.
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

#[test]
fn full_run_with_sound_and_check_ships_and_records_everything() {
    let _machine = shared_machine();
    let fx = fixture(
        &[("shot-01", 1000), ("shot-02", 1500), ("shot-03", 1000)],
        true,
    );
    let (out, json) = fx.run(&["--jobs", "3"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done", "{json}");
    assert_eq!(json["verdict"], "ship");

    let prod = fx.production();
    for id in ["shot-01", "shot-02", "shot-03", "_sound", "_check"] {
        let u = unit(&prod, id);
        assert_eq!(u["state"], "ok", "{id}: {u}");
        let runs = u["runs"].as_array().expect("runs");
        assert_eq!(runs.len(), 1, "{id}");
        assert!(
            runs[0]["input_tokens"].as_u64().expect("tokens") > 0,
            "{id} per-run tokens"
        );
    }
    assert_eq!(unit(&prod, "_check")["runs"][0]["input_tokens"], 2000);
    assert_eq!(unit(&prod, "shot-01")["runs"][0]["input_tokens"], 1000);

    let out_mp4 = fx.project.join(format!("work/out/{SLUG}.mp4"));
    let ms = vh_media::probe_duration_ms(&out_mp4).expect("output decodes");
    assert!((3300..=3700).contains(&ms), "cut is 3.5 s, got {ms} ms");
    assert!(vh_media::probe_has_audio_stream(&out_mp4));

    let timeline = fs::read_to_string(fx.project.join("work/timeline.json")).expect("timeline");
    assert!(
        timeline.contains("produce-sound-master"),
        "sound master attached"
    );
    let check: Value = serde_json::from_str(
        &fs::read_to_string(fx.project.join("work/check.json")).expect("check"),
    )
    .expect("check json");
    assert_eq!(check["verdict"], "ship");

    let ledger = vh_ledger::Ledger::open_read_only(&fx.vault.join("_system/ledger.sqlite3"))
        .expect("ledger");
    let slug = vh_core::ProjectSlug::parse(SLUG).expect("slug");
    let verdict = ledger
        .latest_critic_verdict(&slug)
        .expect("query")
        .unwrap_or_else(|| panic!("verdict recorded; notes: {}", prod["notes"]));
    assert_eq!(verdict.verdict.status, vh_core::CriticStatus::Ship);

    let p1 = fx.prompt("shot-01", 1);
    assert!(p1.contains("STYLE_MARKER") && p1.contains("# Station: huashu-motion"));
    assert!(
        !p1.contains("- Plan:"),
        "a direction replaces the compiled plan"
    );
    assert!(p1.contains("Beat 1 draws one ink line."));
    assert!(
        !p1.contains("Beat 2 draws"),
        "a shot prompt carries only its own shot"
    );
    assert!(fx.prompt("shot-02", 1).contains("# Station: remotion"));
    let notes = prod["notes"].to_string();
    assert!(
        !notes.contains("no station card"),
        "every real card loaded: {notes}"
    );
    let sound_prompt = fx.prompt("_sound", 1);
    assert!(sound_prompt.contains("SOUND_MARKER") && sound_prompt.contains("# Station: Sound"));
    assert_eq!(unit(&prod, "_sound")["output"], "work/shots/_sound/mix.wav");

    // The check run sees labelled sheets made by code, loudness and true peak.
    let check_prompt =
        fs::read_to_string(fx.project.join("work/fake/check-prompt-1.txt")).expect("check prompt");
    assert!(
        check_prompt.contains("`work/check/r1/sheet-1.png`"),
        "{check_prompt}"
    );
    assert!(check_prompt.contains("- True peak: -"), "{check_prompt}");
    assert!(check_prompt.contains(" LUFS integrated"));
    assert!(check_prompt.contains(&format!("- Duration: {ms} ms")));
    assert!(check_prompt.contains("# Station: Final Check"));
    let frames = fs::read_dir(fx.project.join("work/check/r1"))
        .expect("frames")
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("f-"))
        .count();
    assert_eq!(frames, 9, "an opening and two inside frames per shot");
    assert!(
        !check_prompt.contains("opens near black:"),
        "test pattern openings are bright"
    );
    let sheet = fx.project.join("work/check/r1/sheet-1.png");
    let probe = vh_media::probe_json(&sheet).expect("sheet is an image");
    assert!(
        probe.contains("\"width\": 1932"),
        "4 columns of 480 px: {probe}"
    );
    assert!(lock_is_free(&fx.project), "lock released");
}

#[test]
fn failed_shot_is_retried_once_with_the_exact_error() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fx.mode("shot-02", "fail_once");
    let (out, json) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done");
    let prod = fx.production();
    let u = unit(&prod, "shot-02");
    assert_eq!(u["state"], "ok");
    assert_eq!(u["attempt"], 2);
    assert_eq!(u["runs"].as_array().expect("runs").len(), 2);
    assert_eq!(u["runs"][0]["outcome"], "failed");
    let first = u["runs"][0]["error"]
        .as_str()
        .expect("reason of the failed attempt kept");
    assert!(first.contains("FAKE_ERROR_42"), "{first}");
    assert_eq!(u["runs"][1]["outcome"], "ok");
    assert!(
        fx.prompt("shot-02", 2).contains("FAKE_ERROR_42"),
        "retry carries the error"
    );
    assert!(!fx.prompt("shot-02", 1).contains("# Fix this"));
}

#[test]
fn wrong_file_fails_whatever_the_agent_says() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fx.mode("shot-02", "wrong_duration");
    fx.mode("shot-01", "no_result");
    let (out, json) = fx.run(&["--no-check"]);
    assert!(!out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "failed", "{json}");
    let prod = fx.production();
    let u2 = unit(&prod, "shot-02");
    assert_eq!(u2["state"], "failed");
    assert_eq!(u2["attempt"], 2);
    let err = u2["error"].as_str().expect("error");
    assert!(
        err.contains("duration is 1700 ms, expected 1000 ms"),
        "{err}"
    );
    assert!(fx.prompt("shot-02", 2).contains("duration is 1700 ms"));
    let u1 = unit(&prod, "shot-01");
    assert!(
        u1["error"]
            .as_str()
            .expect("error")
            .contains("without writing work/shots/shot-01/result.json"),
        "{u1}"
    );
    assert!(prod["output"].is_null(), "no assembly after a failed shot");
}

#[test]
fn untrusted_clip_paths_are_rejected() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fx.mode("shot-01", "symlink");
    fx.mode("shot-02", "escape");
    let (out, json) = fx.run(&["--no-check"]);
    assert!(!out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "failed");
    let prod = fx.production();
    let e1 = unit(&prod, "shot-01")["error"]
        .as_str()
        .expect("e1")
        .to_owned();
    assert!(e1.contains("symlink"), "{e1}");
    let e2 = unit(&prod, "shot-02")["error"]
        .as_str()
        .expect("e2")
        .to_owned();
    assert!(e2.contains("outside this unit's folder"), "{e2}");
}

#[test]
fn env_broken_stops_new_launches_and_is_reported() {
    let _machine = shared_machine();
    let fx = fixture(
        &[("shot-01", 2000), ("shot-02", 1000), ("shot-03", 1000)],
        false,
    );
    fx.mode("shot-01", "env_broken");
    let (out, json) = fx.run(&["--jobs", "1", "--no-check"]);
    assert!(!out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "env_broken", "{json}");
    assert!(
        json["error"]
            .as_str()
            .expect("error")
            .contains("ffmpeg is missing")
    );
    let prod = fx.production();
    assert_eq!(unit(&prod, "shot-01")["state"], "env_broken");
    assert_eq!(
        unit(&prod, "shot-01")["runs"]
            .as_array()
            .expect("runs")
            .len(),
        1,
        "no retry"
    );
    for id in ["shot-02", "shot-03"] {
        let u = unit(&prod, id);
        assert_eq!(u["state"], "cancelled", "{u}");
        assert_eq!(
            u["runs"].as_array().expect("runs").len(),
            0,
            "{id} never launched"
        );
    }
    assert_eq!(
        fx.calls(),
        vec!["shot shot-01".to_owned()],
        "longest shot first, then nothing"
    );
}

#[test]
fn good_shots_are_cached_and_only_changed_shots_run_again() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], true);
    let (out, _) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(fx.calls().len(), 3);

    let (out, json) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done");
    assert_eq!(fx.calls().len(), 3, "second run launched nothing");
    let prod = fx.production();
    for id in ["shot-01", "shot-02", "_sound"] {
        assert_eq!(unit(&prod, id)["state"], "cached", "{id}");
    }

    let sb_path = fx.project.join("work/storyboard.json");
    let mut sb: HybridStoryboard =
        serde_json::from_str(&fs::read_to_string(&sb_path).expect("read")).expect("parse");
    sb.shots[1].direction = Some("Beat 2 now draws two lines.".to_owned());
    fs::write(&sb_path, serde_json::to_string_pretty(&sb).expect("json")).expect("write");
    let (out, _) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    let calls = fx.calls();
    assert_eq!(calls.len(), 5, "{calls:?}");
    assert!(
        calls[3..].contains(&"shot shot-02".to_owned()),
        "changed shot ran"
    );
    assert!(
        calls[3..].contains(&"sound _sound".to_owned()),
        "sound follows the beats"
    );
    let prod = fx.production();
    assert_eq!(unit(&prod, "shot-01")["state"], "cached");
    assert_eq!(unit(&prod, "shot-02")["state"], "ok");

    // --only forces a shot even when cached.
    let (out, _) = fx.run(&["--no-check", "--only", "shot-01"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(fx.calls().last().map(String::as_str), Some("shot shot-01"));
}

#[test]
fn revise_reruns_only_the_named_shots_then_checks_again() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fs::write(
        fx.project.join("work/fake/check-1.json"),
        r#"{"verdict":"revise","summary":"Shot two is off style.","shots":[{"shot_id":"shot-02","fix":"FIX_NOTE_7 use the ink palette"}]}"#,
    )
    .expect("check-1");
    let (out, json) = fx.run(&[]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["verdict"], "ship", "{json}");
    let prod = fx.production();
    assert_eq!(prod["round"], 2);
    assert_eq!(
        unit(&prod, "shot-01")["runs"]
            .as_array()
            .expect("runs")
            .len(),
        1
    );
    let u2 = unit(&prod, "shot-02");
    assert_eq!(u2["runs"].as_array().expect("runs").len(), 2);
    assert_eq!(u2["runs"][1]["round"], 2);
    assert!(fx.prompt("shot-02", 2).contains("FIX_NOTE_7"));
    assert_eq!(
        unit(&prod, "_check")["runs"]
            .as_array()
            .expect("runs")
            .len(),
        2
    );
    let checks = fx.calls().iter().filter(|c| *c == "check").count();
    assert_eq!(checks, 2);
    assert!(
        fx.project.join("work/out/.superseded").is_dir(),
        "round one cut moved aside, not deleted"
    );
}

#[test]
fn revise_twice_stops_for_the_person() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    let revise = r#"{"verdict":"revise","summary":"Still off.","shots":[{"shot_id":"shot-01","fix":"again"}]}"#;
    fs::write(fx.project.join("work/fake/check-1.json"), revise).expect("w");
    fs::write(fx.project.join("work/fake/check-2.json"), revise).expect("w");
    let (out, json) = fx.run(&[]);
    assert!(!out.status.success(), "revise is not ok: {}", explain(&out));
    assert_eq!(json["state"], "done");
    assert_eq!(json["verdict"], "revise");
    assert_eq!(fx.calls().iter().filter(|c| *c == "check").count(), 2);
    let promoted = fs::read_dir(fx.project.join("deliverables")).map_or(0, |rd| {
        rd.flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "mp4"))
            .count()
    });
    assert_eq!(promoted, 0, "nothing promoted to deliverables/");
}

/// True when no process holds the OS lock on `work/produce.lock`.
fn lock_is_free(project: &Path) -> bool {
    use std::os::fd::AsRawFd;
    let Ok(file) = fs::File::open(project.join("work/produce.lock")) else {
        return true;
    };
    // SAFETY: flock on a descriptor we own; released when `file` closes.
    unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) == 0 }
}

fn wait_for_hanging_agents(fx: &Fixture, shots: &[&str]) -> Vec<i32> {
    let mut pids = Vec::new();
    for shot in shots {
        let dir = fx.project.join(format!("work/shots/{shot}"));
        assert!(
            wait_until(Duration::from_secs(15), || read_pid(&dir.join("child.pid"))
                .is_some()),
            "{shot} agent did not start"
        );
        pids.push(read_pid(&dir.join("agent.pid")).expect("agent pid"));
        pids.push(read_pid(&dir.join("child.pid")).expect("child pid"));
    }
    pids
}

#[test]
fn cancel_command_stops_every_run_leaves_no_child_and_refuses_a_second_production() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fx.mode("shot-01", "hang");
    fx.mode("shot-02", "hang");
    let mut child = fx.spawn_run(&["--jobs", "2", "--no-check"]);
    let pids = wait_for_hanging_agents(&fx, &["shot-01", "shot-02"]);
    assert!(pids.iter().all(|p| pid_alive(*p)));

    let (second, json) = fx.run(&[]);
    assert!(!second.status.success());
    assert!(
        json["error"]
            .as_str()
            .is_some_and(|e| e.contains("already running")),
        "{json}"
    );

    let cancel = fx
        .command(&["cancel", "--slug", SLUG])
        .output()
        .expect("cancel");
    assert!(cancel.status.success(), "{}", explain(&cancel));
    let t = Instant::now();
    assert!(
        wait_until(Duration::from_secs(10), || child
            .try_wait()
            .ok()
            .flatten()
            .is_some()),
        "clipnic produce did not exit after cancel"
    );
    let stopped_in = t.elapsed();
    assert!(
        stopped_in < Duration::from_secs(3),
        "stopped in {stopped_in:?}"
    );
    assert!(
        wait_until(Duration::from_secs(3), || pids
            .iter()
            .all(|p| !pid_alive(*p))),
        "processes left: {:?}",
        pids.iter().filter(|p| pid_alive(**p)).collect::<Vec<_>>()
    );
    let prod = fx.production();
    assert_eq!(prod["state"], "cancelled");
    for id in ["shot-01", "shot-02"] {
        assert_eq!(unit(&prod, id)["state"], "cancelled", "{id}");
    }
    assert!(lock_is_free(&fx.project));
    assert!(!fx.project.join("work/produce.cancel").exists());
}

#[test]
fn ctrl_c_cancels_and_leaves_no_child() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000)], false);
    fx.mode("shot-01", "hang");
    let mut child = fx.spawn_run(&["--no-check"]);
    let pids = wait_for_hanging_agents(&fx, &["shot-01"]);
    let vh_pid = i32::try_from(child.id()).expect("pid");
    // SAFETY: plain signal delivery to our own child process.
    unsafe {
        libc::kill(vh_pid, libc::SIGINT);
    }
    assert!(
        wait_until(Duration::from_secs(10), || child
            .try_wait()
            .ok()
            .flatten()
            .is_some()),
        "clipnic produce did not exit after Ctrl+C"
    );
    assert!(
        wait_until(Duration::from_secs(3), || pids
            .iter()
            .all(|p| !pid_alive(*p))),
        "processes left after Ctrl+C"
    );
    assert_eq!(fx.production()["state"], "cancelled");
}

#[test]
fn six_one_second_shots_with_six_jobs_finish_well_under_three_seconds() {
    let _machine = MACHINE
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ids: Vec<String> = (1..=6).map(|i| format!("shot-0{i}")).collect();
    let shots: Vec<(&str, u64)> = ids.iter().map(|s| (s.as_str(), 1000)).collect();
    let fx = fixture(&shots, false);
    fs::write(fx.project.join("work/fake/sleep"), "1").expect("sleep");
    // Encode the clip once before the clock starts, so the test measures scheduling.
    let premade = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=size=320x180:rate=30",
        ])
        .args([
            "-t",
            "1",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
        ])
        .arg(fx.project.join("work/fake/clip-1000.mp4"))
        .stdin(Stdio::null())
        .output()
        .expect("ffmpeg");
    assert!(premade.status.success(), "{}", explain(&premade));
    let t = Instant::now();
    let (out, json) = fx.run(&["--jobs", "6", "--no-check"]);
    let wall = t.elapsed();
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done");
    let prod = fx.production();
    let shots_ms = prod["phases"]
        .as_array()
        .expect("phases")
        .iter()
        .find(|p| p["phase"] == "shots")
        .and_then(|p| p["elapsed_ms"].as_u64())
        .expect("shots phase");
    eprintln!("six 1 s shots, 6 jobs: shots phase {shots_ms} ms, whole run with render {wall:?}");
    for u in prod["units"].as_array().expect("units") {
        eprintln!(
            "  {} engine run {} ms, unit total {} ms",
            u["id"], u["runs"][0]["duration_ms"], u["elapsed_ms"]
        );
    }
    let serial_ms: u64 = prod["units"]
        .as_array()
        .expect("units")
        .iter()
        .filter_map(|u| u["elapsed_ms"].as_u64())
        .sum();
    assert!(shots_ms >= 1000, "each fake shot sleeps 1 s");
    assert!(
        shots_ms * 3 < serial_ms,
        "units overlapped: phase {shots_ms} ms against {serial_ms} ms of unit time"
    );
    assert!(
        shots_ms < 3000,
        "six 1 s shots with 6 jobs took {shots_ms} ms"
    );
}

#[test]
fn sound_beats_equal_the_assembled_start_times_with_a_dissolve() {
    let _machine = shared_machine();
    let fx = fixture(
        &[("shot-01", 1000), ("shot-02", 1000), ("shot-03", 1000)],
        true,
    );
    let sb_path = fx.project.join("work/storyboard.json");
    let mut sb: HybridStoryboard =
        serde_json::from_str(&fs::read_to_string(&sb_path).expect("read")).expect("parse");
    sb.shots[1].transition_in = Some("dissolve".to_owned());
    sb.shots[1].transition_ms = Some(400);
    fs::write(&sb_path, serde_json::to_string_pretty(&sb).expect("json")).expect("write");

    let (out, json) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done");

    let history: vh_timeline::TimelineHistory = serde_json::from_str(
        &fs::read_to_string(fx.project.join("work/timeline.json")).expect("timeline"),
    )
    .expect("parse timeline");
    let tl = &history.current.timeline;
    assert_eq!(
        tl.video_clips[1].transition_in,
        vh_timeline::TransitionKind::Dissolve
    );
    assert_eq!(
        tl.video_clips[2].transition_in,
        vh_timeline::TransitionKind::Cut
    );
    let prompt = fx.prompt("_sound", 1);
    for (idx, id) in ["shot-01", "shot-02", "shot-03"].iter().enumerate() {
        let start = tl.clip_start_ms(idx);
        let line = format!("- {id} at {:.2} s", start as f64 / 1000.0);
        assert!(prompt.contains(&line), "{line} missing from:\n{prompt}");
    }
    assert_eq!(tl.clip_start_ms(1), 600);
    assert!(prompt.contains("runs 2.60 s"), "{prompt}");
    let ms = vh_media::probe_duration_ms(&fx.project.join(format!("work/out/{SLUG}.mp4")))
        .expect("output");
    assert!((2500..=2700).contains(&ms), "cut is 2.6 s, got {ms} ms");
}

#[test]
fn checker_naming_sound_reruns_only_the_sound() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], true);
    fs::write(
        fx.project.join("work/fake/check-1.json"),
        r#"{"verdict":"revise","summary":"Mix too hot.","shots":[{"shot_id":"_sound","fix":"SOUND_FIX_3 lower the peaks"}]}"#,
    )
    .expect("check-1");
    let (out, json) = fx.run(&[]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["verdict"], "ship", "{json}");
    let calls = fx.calls();
    let shot_calls = calls.iter().filter(|c| c.starts_with("shot ")).count();
    let sound_calls = calls.iter().filter(|c| *c == "sound _sound").count();
    assert_eq!((shot_calls, sound_calls), (2, 2), "{calls:?}");
    assert!(fx.prompt("_sound", 2).contains("SOUND_FIX_3"));
    let prod = fx.production();
    assert_eq!(unit(&prod, "_sound")["runs"][1]["round"], 2);
    assert_eq!(prod["round"], 2);
}

#[test]
fn a_persons_note_reruns_only_that_shot_with_the_note_as_its_fix() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], true);
    let (out, _) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(fx.calls().len(), 3);

    let (out, json) = fx.run(&["--no-check", "--fix", "shot-02=PERSON_NOTE_9 slower ink"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done");
    let calls = fx.calls();
    assert_eq!(calls[3..], ["shot shot-02".to_owned()], "{calls:?}");
    let prompt = fx.prompt("shot-02", 2);
    assert!(prompt.contains("# Fix this") && prompt.contains("PERSON_NOTE_9 slower ink"));
    let prod = fx.production();
    assert_eq!(unit(&prod, "shot-02")["fix"], "PERSON_NOTE_9 slower ink");
    assert_eq!(unit(&prod, "shot-01")["state"], "cached");
    assert_eq!(unit(&prod, "_sound")["state"], "cached");

    let (out, _) = fx.run(&["--no-check", "--fix", "_sound=SOUND_NOTE_4 softer"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(fx.calls()[4..], ["sound _sound".to_owned()]);
    assert!(fx.prompt("_sound", 2).contains("SOUND_NOTE_4 softer"));

    for bad in ["shot-99=x", "shot-01=  ", "no-equals-sign"] {
        let (out, _) = fx.run(&["--no-check", "--fix", bad]);
        assert!(!out.status.success(), "--fix {bad} must be refused");
    }
    assert_eq!(fx.calls().len(), 5, "a refused note starts no run");
}

#[test]
fn a_shot_opening_on_black_is_measured_and_named_to_the_checker() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fx.mode("shot-02", "dark_open");
    let (out, json) = fx.run(&[]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["verdict"], "ship");
    let check_prompt =
        fs::read_to_string(fx.project.join("work/fake/check-prompt-1.txt")).expect("check prompt");
    assert!(
        check_prompt.contains("- shot-02 opens near black: mean brightness 0% at 1.07 s"),
        "{check_prompt}"
    );
    assert!(!check_prompt.contains("shot-01 opens near black"));
}

#[test]
fn captions_stay_on_the_track_and_are_burned_only_when_asked() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    let sb_path = fx.project.join("work/storyboard.json");
    let mut sb: HybridStoryboard =
        serde_json::from_str(&fs::read_to_string(&sb_path).expect("read")).expect("parse");
    sb.shots[0].caption_text = Some("CAPTION WORDS HERE".to_owned());
    fs::write(&sb_path, serde_json::to_string_pretty(&sb).expect("json")).expect("write");
    let cut = fx.project.join(format!("work/out/{SLUG}.mp4"));
    let frame_md5 = |cut: &Path| {
        let out = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-ss", "0.5", "-i"])
            .arg(cut)
            .args(["-frames:v", "1", "-f", "md5", "-"])
            .stdin(Stdio::null())
            .output()
            .expect("ffmpeg");
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    };

    let (out, _) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    let history: vh_timeline::TimelineHistory = serde_json::from_str(
        &fs::read_to_string(fx.project.join("work/timeline.json")).expect("timeline"),
    )
    .expect("parse timeline");
    assert_eq!(
        history.current.timeline.captions.len(),
        1,
        "caption kept on the track"
    );
    assert!(
        history.current.timeline.is_track_visible("T1"),
        "timeline itself is unchanged"
    );
    let plain = frame_md5(&cut);

    let (out, _) = fx.run(&["--no-check", "--burn-captions"]);
    assert!(out.status.success(), "{}", explain(&out));
    let burned = frame_md5(&cut);
    assert!(
        plain.starts_with("MD5=") && burned.starts_with("MD5="),
        "{plain} {burned}"
    );
    assert_ne!(plain, burned, "--burn-captions draws the caption");

    let (out, _) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(
        frame_md5(&cut),
        plain,
        "default render has no caption in the picture"
    );
}

#[test]
fn shot_ids_starting_with_underscore_are_refused_before_anything_runs() {
    let _machine = shared_machine();
    for bad in ["_sound", "_check", "_x"] {
        let fx = fixture(&[("shot-01", 1000), (bad, 1000)], true);
        let (out, json) = fx.run(&["--no-check"]);
        assert!(!out.status.success(), "{bad} must be refused");
        assert!(
            json["error"]
                .as_str()
                .unwrap_or("")
                .contains("starts with '_'"),
            "{json}"
        );
        assert!(fx.calls().is_empty(), "nothing launched for {bad}");
        assert!(lock_is_free(&fx.project));
    }
}

#[test]
fn a_clip_that_passes_the_checks_is_kept_when_the_agent_exits_non_zero() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fx.mode("shot-02", "ok_exit1");
    let (out, json) = fx.run(&["--no-check"]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done");
    let prod = fx.production();
    let u = unit(&prod, "shot-02");
    assert_eq!(u["state"], "ok");
    assert_eq!(u["runs"].as_array().expect("runs").len(), 1, "no retry");
    assert_eq!(u["runs"][0]["exit_code"], 1);
    let note = u["notes"][0].as_str().expect("note on the unit");
    assert!(
        note.contains("exited with code 1") && note.contains("kept"),
        "{note}"
    );
    assert!(
        unit(&prod, "shot-01").get("notes").is_none(),
        "clean exit, no note"
    );
}

#[test]
fn an_unwritable_production_record_stops_the_run_and_says_so() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000)], false);
    fs::create_dir_all(fx.project.join("work/production.json")).expect("dir in the way");
    let (out, json) = fx.run(&["--no-check"]);
    assert!(!out.status.success(), "{}", explain(&out));
    assert_eq!(json["ok"], false);
    let err = json["error"].as_str().expect("error");
    assert!(
        err.contains("could not write work/production.json"),
        "{err}"
    );
    assert!(fx.calls().is_empty(), "nothing launched");
    assert!(lock_is_free(&fx.project));
}

const CRASH_SHOTS: [&str; 2] = ["shot-01", "shot-02"];

struct CrashAgents(Vec<i32>);

impl Drop for CrashAgents {
    fn drop(&mut self) {
        for &pid in &self.0 {
            if pid > 1 && pid_alive(pid) {
                // SAFETY: only the fixture's agent and sleep PIDs on a failed assertion.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                }
            }
        }
    }
}

fn kill_production(fx: &Fixture, mode: &str) -> CrashAgents {
    for shot in CRASH_SHOTS {
        fx.mode(shot, mode);
    }
    let mut child = fx.spawn_run(&["--jobs", "2", "--no-check"]);
    let agents = CrashAgents(wait_for_hanging_agents(fx, &CRASH_SHOTS));
    assert!(agents.0.iter().all(|&pid| pid_alive(pid)));
    assert!(wait_until(Duration::from_secs(5), || {
        let prod = fx.production();
        CRASH_SHOTS
            .iter()
            .all(|id| unit(&prod, id)["process"]["pgid"].is_u64())
    }));
    child.kill().expect("SIGKILL clipnic");
    child.wait().expect("reap clipnic");
    agents
}

#[test]
fn agents_and_workers_die_with_a_killed_production() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    let agents = kill_production(&fx, "hang");
    assert!(
        wait_until(Duration::from_secs(2), || agents
            .0
            .iter()
            .all(|&pid| !pid_alive(pid))),
        "agents or workers survived SIGKILL of clipnic: {:?}",
        agents.0
    );
    assert_eq!(fx.production()["state"], "producing");
    let status = fx
        .command(&["status", "--slug", SLUG])
        .output()
        .expect("status");
    let seen: Value = serde_json::from_slice(&status.stdout).expect("status json");
    assert_eq!(
        seen["state"], "stopped",
        "status sees the dead owner: {seen}"
    );
    assert_eq!(seen["alive"], false);
}

#[test]
fn cancel_stops_recorded_leftovers_of_a_killed_production() {
    check_leftovers("cancel");
}

#[test]
fn next_start_stops_recorded_leftovers_of_a_killed_production() {
    check_leftovers("run");
}

fn check_leftovers(stopper: &str) {
    use std::os::unix::process::CommandExt as _;

    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    // With setsid escape closed, detached agents die with a SIGKILLed clipnic run too.
    let detached = kill_production(&fx, "detached");
    assert!(
        wait_until(Duration::from_secs(2), || detached
            .0
            .iter()
            .all(|&pid| !pid_alive(pid))),
        "setsid agents must die with SIGKILL of clipnic: {:?}",
        detached.0
    );

    // Spawn two standalone leftover process groups (each leader + child sleeper) outside clipnic's
    // worker cgroup and record their real (pgid, start_ticks) in work/production.json so both
    // CLI leftover-cleanup paths (cancel and next start) are still exercised end to end.
    let mut leaders = Vec::new();
    let mut raw_pids = Vec::new();
    for shot in CRASH_SHOTS {
        let pid_file = fx.project.join(format!("work/fake/{shot}.leftover.pid"));
        let mut cmd = std::process::Command::new("/bin/sh");
        cmd.args([
            "-c",
            &format!(
                "/bin/sleep 60 &\necho $! > \"{}\"\n/bin/sleep 60\n",
                pid_file.display()
            ),
        ])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .process_group(0);
        let child = cmd.spawn().expect("spawn leftover group");
        let leader = i32::try_from(child.id()).expect("leader pid");
        let deadline = Instant::now() + Duration::from_secs(3);
        let sub_pid: i32 = loop {
            if let Ok(raw) = fs::read_to_string(&pid_file)
                && let Ok(p) = raw.trim().parse::<i32>()
            {
                break p;
            }
            assert!(
                Instant::now() < deadline,
                "leftover sleeper never wrote pid"
            );
            std::thread::sleep(Duration::from_millis(5));
        };
        raw_pids.push(leader);
        raw_pids.push(sub_pid);
        leaders.push(child);
    }
    let agents = CrashAgents(raw_pids);
    let pids = &agents.0;
    assert!(pids.iter().all(|&pid| pid_alive(pid)));

    let mut prod = fx.production();
    for (shot, &leader) in CRASH_SHOTS.iter().zip(pids.iter().step_by(2)) {
        let stat = fs::read_to_string(format!("/proc/{leader}/stat")).expect("agent stat");
        let ticks: u64 = stat
            .rsplit_once(')')
            .unwrap()
            .1
            .split_whitespace()
            .nth(19)
            .expect("start time")
            .parse()
            .unwrap();
        let unit = prod["units"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|u| u["id"] == *shot)
            .expect("shot");
        assert_ne!(unit["process"]["pgid"], leader);
        unit["process"] = serde_json::json!({"pgid": leader, "start_ticks": ticks});
    }
    fs::write(fx.project.join("work/production.json"), prod.to_string()).expect("stale record");
    fs::remove_file(fx.project.join("work/fake/shot-01.mode")).expect("mode");
    fs::remove_file(fx.project.join("work/fake/shot-02.mode")).expect("mode");
    if stopper == "cancel" {
        let out = fx
            .command(&["cancel", "--slug", SLUG])
            .output()
            .expect("cancel");
        for child in &mut leaders {
            let _ = child.try_wait();
        }
        assert!(
            wait_until(Duration::from_secs(3), || {
                for child in &mut leaders {
                    let _ = child.try_wait();
                }
                pids.iter().all(|p| !pid_alive(*p))
            }),
            "cancel left processes {pids:?}: {}",
            explain(&out)
        );
        let prod = fx.production();
        assert_eq!(prod["state"], "cancelled", "{prod}");
        assert!(
            prod["notes"].to_string().contains("stopped 2 leftover"),
            "{prod}"
        );
    } else {
        let (out, json) = fx.run(&["--no-check"]);
        assert!(out.status.success(), "{}", explain(&out));
        assert_eq!(json["state"], "done");
        assert!(
            wait_until(Duration::from_secs(3), || {
                for child in &mut leaders {
                    let _ = child.try_wait();
                }
                pids.iter().all(|p| !pid_alive(*p))
            }),
            "next start left processes: {pids:?}"
        );
        assert!(
            json["notes"].to_string().contains("stopped 2 leftover"),
            "{json}"
        );
    }
    for mut child in leaders {
        let _ = child.wait();
    }
    assert!(lock_is_free(&fx.project));
}

#[test]
fn start_returns_once_the_detached_production_is_live_and_it_finishes_on_its_own() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fs::write(fx.project.join("work/fake/sleep"), "2").expect("sleep");
    let t = Instant::now();
    let out = fx
        .command(&[
            "start",
            "--slug",
            SLUG,
            "--no-check",
            "--fix",
            "shot-02=START_NOTE_5",
        ])
        .output()
        .expect("start");
    let returned_after = t.elapsed();
    let json: Value = serde_json::from_slice(&out.stdout).expect("start json");
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["ok"], true, "{json}");
    assert_eq!(json["state"], "producing", "{json}");
    assert!(
        returned_after < Duration::from_secs(2),
        "start waited {returned_after:?}"
    );
    let status = fx
        .command(&["status", "--slug", SLUG])
        .output()
        .expect("status");
    let live: Value = serde_json::from_slice(&status.stdout).expect("status json");
    assert_eq!(
        live["alive"], true,
        "a running production reads as alive: {live}"
    );
    let pid = i32::try_from(json["pid"].as_u64().expect("pid")).expect("pid");
    // SAFETY: getsid only reads the session id of a process.
    assert_eq!(
        unsafe { libc::getsid(pid) },
        pid,
        "the run leads its own session"
    );

    let (second, again) = fx.run(&["--no-check"]);
    assert!(!second.status.success());
    assert!(
        again["error"].to_string().contains("already running"),
        "{again}"
    );

    assert!(
        wait_until(Duration::from_secs(60), || !pid_alive(pid)),
        "detached production did not finish"
    );
    let prod = fx.production();
    assert_eq!(prod["state"], "done", "{prod}");
    assert_eq!(
        unit(&prod, "shot-02")["fix"],
        "START_NOTE_5",
        "flags reach the run"
    );
    let log = fs::read_to_string(fx.project.join("work/produce.log")).expect("log");
    assert!(log.contains("[produce] shot-01 ok"), "{log}");
    assert!(
        log.contains("\"state\":\"done\""),
        "summary at the end of the log: {log}"
    );
}

#[test]
fn start_reports_a_production_that_cannot_start() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000)], false);
    fs::remove_file(fx.project.join("work/STYLE.md")).expect("rm style");
    let out = fx
        .command(&["start", "--slug", SLUG])
        .output()
        .expect("start");
    assert!(!out.status.success());
    let json: Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(json["ok"], false);
    assert!(
        json["log_tail"].as_str().unwrap_or("").contains("STYLE.md"),
        "{json}"
    );
    assert_eq!(fx.calls().len(), 0, "nothing launched");
}

#[test]
fn fixed_list_reaches_every_shot_and_checker_prompt_and_only_differing_shot_is_redone() {
    let _machine = shared_machine();
    let fx = fixture(
        &[("shot-01", 1000), ("shot-02", 1000), ("shot-03", 1000)],
        false,
    );
    let fixed_block = "\
- Mug: matte charcoal stoneware cup, curved handle, no glass, no logo.
- Host: Daniel in a dark grey crewneck, chest-up framing.
- Labels: Inter Bold 44 px titles, Inter Medium 28 px captions, never serif.
- Palette: #111214 background, #F5F2EB ink, #D97742 accent.
- Light: warm side window light from camera left, soft shadow, no neon glow.";
    let style = format!(
        "# Tea Film Style\n\n## Must not change\n{fixed_block}\n\n## Motion\nHold proof shots 3 seconds.\n"
    );
    fs::write(fx.project.join("work/STYLE.md"), &style).expect("write style");
    fs::write(
        fx.project.join("work/fake/check-1.json"),
        r#"{"verdict":"revise","summary":"shot-02 used a glass mug instead of matte charcoal stoneware.","shots":[{"shot_id":"shot-02","fix":"Use the matte charcoal stoneware cup with curved handle from Must not change."}]}"#,
    )
    .expect("check-1");
    fs::write(
        fx.project.join("work/fake/check-2.json"),
        r#"{"verdict":"ship","summary":"All shots match the fixed list.","shots":[]}"#,
    )
    .expect("check-2");

    let (out, json) = fx.run(&[]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done", "{json}");
    assert_eq!(json["verdict"], "ship", "{json}");
    let prod = fx.production();
    assert_eq!(prod["round"], 2, "{prod}");
    assert!(
        !json["notes"].to_string().contains("Must not change"),
        "no missing-list note when list is present: {json}"
    );

    for shot in ["shot-01", "shot-02", "shot-03"] {
        let prompt = fs::read_to_string(fx.project.join(format!("work/shots/{shot}/prompt-1.txt")))
            .expect("shot prompt");
        assert!(
            prompt.contains("# Must not change (word for word from work/STYLE.md)"),
            "{shot} missing fixed-list header"
        );
        assert!(
            prompt.contains(fixed_block),
            "{shot} missing verbatim fixed list"
        );
    }

    let check_prompt =
        fs::read_to_string(fx.project.join("work/fake/check-prompt-1.txt")).expect("check prompt");
    assert!(check_prompt.contains("# Must not change (word for word from work/STYLE.md)"));
    assert!(check_prompt.contains(fixed_block));

    let attempts = |id: &str| {
        fs::read_to_string(fx.project.join(format!("work/fake/{id}.attempts")))
            .expect("attempts")
            .trim()
            .to_owned()
    };
    assert_eq!(attempts("shot-01"), "1");
    assert_eq!(
        attempts("shot-02"),
        "2",
        "only the differing shot is redone"
    );
    assert_eq!(attempts("shot-03"), "1");
}

#[test]
fn plan_without_fixed_list_still_runs_and_says_so() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000), ("shot-02", 1000)], false);
    fs::write(
        fx.project.join("work/STYLE.md"),
        "# Style\nWarm editorial tone, clean cuts.\n",
    )
    .expect("write style");

    let (out, json) = fx.run(&[]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["state"], "done", "{json}");
    assert_eq!(json["verdict"], "ship", "{json}");
    assert!(
        json["notes"]
            .to_string()
            .contains("work/STYLE.md has no 'Must not change' fixed list"),
        "expected missing fixed-list note: {json}"
    );

    let check_prompt =
        fs::read_to_string(fx.project.join("work/fake/check-prompt-1.txt")).expect("check prompt");
    assert!(
        check_prompt.contains("Fixed list: none in work/STYLE.md"),
        "checker prompt should note missing fixed list: {check_prompt}"
    );
}

#[test]
fn pipeline_master_and_opening_counts() {
    let _machine = shared_machine();
    let fx = fixture(
        &[("shot-01", 1000), ("shot-02", 1500), ("shot-03", 1000)],
        true,
    );
    let shims = tempfile::tempdir().expect("tool shims");
    let bin = shims.path();
    for tool in ["ffmpeg", "ffprobe"] {
        let shim = bin.join(tool);
        fs::write(
            &shim,
            format!(
                r#"#!/bin/sh
printf '%s\n' "$*" >> "$LOG_DIR/{tool}.log"
PATH="$REAL_PATH" exec {tool} "$@"
"#
            ),
        )
        .unwrap();
        fs::set_permissions(shim, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = std::env::var("PATH").unwrap();
    let out = fx
        .command(&["run", "--slug", SLUG, "--jobs", "3"])
        .env("LOG_DIR", bin)
        .env("REAL_PATH", &path)
        .env("PATH", format!("{}:{path}", bin.display()))
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", explain(&out));
    let probes = fs::read_to_string(bin.join("ffprobe.log")).unwrap();
    let frames = fs::read_to_string(bin.join("ffmpeg.log")).unwrap();
    let master = probes
        .lines()
        .filter(|s| s.contains(".vh-stage-tl") || s.contains(".vh-production-"))
        .count();
    let openings: Vec<_> = frames
        .lines()
        .filter(|s| s.contains("signalstats") || s.contains(" opens"))
        .collect();
    assert_eq!((master, openings.len()), (1, 3));
    assert!(
        openings
            .iter()
            .all(|s| s.contains("signalstats") && s.contains(" opens"))
    );
}

#[test]
fn regression_p2_blocked_check_retries_once_marks_blocked_and_exits_nonzero() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000)], false);
    // Both check attempts return prose with no verdict JSON object.
    fs::create_dir_all(fx.project.join("work/fake")).expect("mkdir fake");
    fs::write(
        fx.project.join("work/fake/check-1.json"),
        "Not JSON at all on attempt 1",
    )
    .expect("write check-1");
    fs::write(
        fx.project.join("work/fake/check-2.json"),
        "Still not JSON on attempt 2",
    )
    .expect("write check-2");

    let (out, json) = fx.run(&[]);
    assert_eq!(
        out.status.code(),
        Some(3),
        "blocked check must exit with distinct non-zero code 3: {}",
        explain(&out)
    );
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["state"], "done", "{json}");
    assert_eq!(json["verdict"], "blocked", "{json}");

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        !stderr.contains("[produce] _check ok"),
        "blocked check must never log `_check ok`: {stderr}"
    );
    assert!(
        stderr.contains("[produce] _check blocked"),
        "blocked check must log `_check blocked`: {stderr}"
    );

    let prod = fx.production();
    let check_unit = unit(&prod, "_check");
    assert_eq!(check_unit["state"], "blocked", "{check_unit}");
    assert_eq!(check_unit["attempt"], 2, "must retry check once: {check_unit}");
    let runs = check_unit["runs"].as_array().expect("runs");
    assert_eq!(runs.len(), 2, "{check_unit}");
    assert_eq!(runs[0]["outcome"], "failed");
    assert_eq!(runs[1]["outcome"], "blocked");
    assert!(
        fx.project.join("work/check/r1/response.txt").is_file(),
        "raw check response must be persisted to work/check/r1/response.txt"
    );
    assert!(
        fx.project
            .join("work/check/r1/response-attempt-1.txt")
            .is_file()
            && fx
                .project
                .join("work/check/r1/response-attempt-2.txt")
                .is_file(),
        "per-attempt raw check responses must be preserved without clobbering attempt 1"
    );

    // M5: `produce status` on a blocked production must also report ok:false, verdict:blocked, exit 3.
    let status_out = fx
        .command(&["status", "--slug", SLUG])
        .output()
        .expect("run produce status");
    assert_eq!(
        status_out.status.code(),
        Some(3),
        "produce status on blocked cut must exit 3: {}",
        explain(&status_out)
    );
    let status_json: Value = serde_json::from_slice(&status_out.stdout).expect("status json");
    assert_eq!(status_json["ok"], false, "{status_json}");
    assert_eq!(status_json["verdict"], "blocked", "{status_json}");

    // Anti-slideshow summary is also recorded on production.json and passed to _check.
    assert!(prod["anti_slideshow"].is_object(), "{prod}");
    let check_prompt =
        fs::read_to_string(fx.project.join("work/fake/check-prompt-1.txt")).expect("check prompt");
    assert!(
        check_prompt.contains("- Anti-slideshow:"),
        "check prompt must include deterministic anti-slideshow telemetry: {check_prompt}"
    );

    // Failures log captures blocked check context.
    let failures =
        fs::read_to_string(fx.vault.join("_system/logs/failures.jsonl")).expect("failures.jsonl");
    assert!(
        failures.contains("\"unit_id\":\"_check\"") && failures.contains("\"clipnic_version\""),
        "{failures}"
    );
}

#[test]
fn regression_p5_qc_visual_never_returns_false_green_without_media() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000)], false);

    // Before any render/promotion, qc visual must NOT return false-green ok:true.
    let out = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .args([
            "--vault",
            fx.vault.to_str().unwrap(),
            "--json",
            "qc",
            "visual",
            "--slug",
            SLUG,
        ])
        .output()
        .expect("run qc visual empty");
    assert!(
        !out.status.success(),
        "qc visual without media must exit non-zero: {}",
        explain(&out)
    );
    let json: Value = serde_json::from_slice(&out.stdout).expect("qc json");
    assert_eq!(json["ok"], false, "{json}");
    assert_eq!(json["status"], "no_media", "{json}");
    assert!(json["media_path"].is_null(), "{json}");

    // With explicit --input pointing to a real clip, qc visual inspects it and succeeds.
    let sample = fx.project.join("work/sample-qc.mp4");
    let st = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc2=duration=1:size=640x360:rate=30",
            "-pix_fmt",
            "yuv420p",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
        ])
        .arg(&sample)
        .status()
        .expect("ffmpeg sample");
    assert!(st.success());

    let out2 = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .args([
            "--vault",
            fx.vault.to_str().unwrap(),
            "--json",
            "qc",
            "visual",
            "--slug",
            SLUG,
            "--input",
            sample.to_str().unwrap(),
        ])
        .output()
        .expect("run qc visual with input");
    assert!(
        out2.status.success(),
        "qc visual with valid --input must succeed: {}",
        explain(&out2)
    );
    let json2: Value = serde_json::from_slice(&out2.stdout).expect("qc2 json");
    assert_eq!(json2["ok"], true, "{json2}");
    assert_eq!(json2["status"], "checked", "{json2}");
    assert!(json2["media_path"].as_str().is_some(), "{json2}");

    // H2: 0-byte, truncated, and plain-text inputs must NEVER return false-green ok:true.
    let empty_mp4 = fx.project.join("work/empty.mp4");
    fs::write(&empty_mp4, b"").expect("write empty");
    let trunc_mp4 = fx.project.join("work/truncated.mp4");
    let real_bytes = fs::read(&sample).expect("read sample");
    fs::write(&trunc_mp4, &real_bytes[..real_bytes.len().min(300)]).expect("write truncated");
    let text_file = fx.project.join("work/plain.txt");
    fs::write(&text_file, "not a video file\n").expect("write text");
    for bad in [&empty_mp4, &trunc_mp4, &text_file] {
        let bad_out = Command::new(env!("CARGO_BIN_EXE_clipnic"))
            .args([
                "--vault",
                fx.vault.to_str().unwrap(),
                "--json",
                "qc",
                "visual",
                "--slug",
                SLUG,
                "--input",
                bad.to_str().unwrap(),
            ])
            .output()
            .expect("run qc visual bad input");
        assert!(
            !bad_out.status.success(),
            "qc visual on undecodable {:?} must exit non-zero: {}",
            bad,
            explain(&bad_out)
        );
        let bj: Value = serde_json::from_slice(&bad_out.stdout).expect("bad json");
        assert_eq!(bj["ok"], false, "{bj}");
        assert_eq!(bj["status"], "undecodable_media", "{bj}");
    }

    // L1: symlinked ancestor directory must be refused cleanly.
    let real_dir = fx.project.join("work/realdir");
    fs::create_dir_all(&real_dir).expect("mkdir realdir");
    fs::copy(&sample, real_dir.join("clip.mp4")).expect("copy clip");
    let link_dir = fx.project.join("work/dirlink");
    std::os::unix::fs::symlink(&real_dir, &link_dir).expect("symlink dir");
    let anc_out = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .args([
            "--vault",
            fx.vault.to_str().unwrap(),
            "--json",
            "qc",
            "visual",
            "--slug",
            SLUG,
            "--input",
            link_dir.join("clip.mp4").to_str().unwrap(),
        ])
        .output()
        .expect("run qc visual symlink ancestor");
    assert!(
        !anc_out.status.success(),
        "qc visual through symlinked ancestor must exit non-zero: {}",
        explain(&anc_out)
    );
    let aj: Value = serde_json::from_slice(&anc_out.stdout).expect("anc json");
    assert_eq!(aj["ok"], false, "{aj}");
    assert_eq!(aj["status"], "invalid_input", "{aj}");
}

#[test]
fn regression_p3_produce_workers_and_verifier_receive_mcp_isolation_flags() {
    let _machine = shared_machine();
    let fx = fixture(&[("shot-01", 1000)], false);
    let (out, json) = fx.run(&[]);
    assert!(out.status.success(), "{}", explain(&out));
    assert_eq!(json["verdict"], "ship", "{json}");
    let argv = fs::read_to_string(fx.project.join("work/fake/argv.log")).expect("argv.log");
    assert!(
        argv.contains("--disable-slash-commands"),
        "agy produce workers/verifier must pass --disable-slash-commands: {argv}"
    );
    assert!(
        argv.contains("mcp(*)") && argv.contains("mcp(*/*)"),
        "agy produce workers/verifier must deny MCP tools via --settings: {argv}"
    );
}
