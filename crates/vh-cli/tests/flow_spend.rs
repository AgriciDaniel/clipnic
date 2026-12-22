//! Paid Veo calls: money is spent only on the shot a person approved, and only when the result
//! can be kept. A fake `curl` stands in for the network, so nothing here can reach Google.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use vh_core::{ApprovalDecision, ClientRequestId, DecisionChannel};
use vh_ledger::{ApprovalRecord, Ledger};

const SLUG: &str = "spend-demo";

struct Studio {
    tmp: tempfile::TempDir,
    shot_id: String,
    /// Empty when the key comes from the `with-key` helper.
    key: &'static str,
    /// The real state: Google has shut the model down.
    shut_down: bool,
}

impl Studio {
    /// A project with one Flow shot. The fake `curl` records each call with its address and body,
    /// then runs `extra` with `$out` set to the staged output path.
    fn new(extra: &str) -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("bin");
        fs::create_dir(&bin).unwrap();
        let curl = bin.join("curl");
        fs::write(
            &curl,
            format!(
                "#!/bin/sh\nfor url in \"$@\"; do :; done\nhow=GET\nwhile [ \"$1\" != -o ]; do\nif [ \"$1\" = --data-raw ]; then how=POST; printf %s \"$2\" > \"$FAKE_DIR/body\"; printf %s \"$url\" > \"$FAKE_DIR/url\"; fi\nshift; done\nout=$2\n[ -n \"$(cat)\" ] && key=key || key=nokey\necho \"$how $key $url\" >> \"$FAKE_DIR/calls\"\n{extra}\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
        let mut studio = Self {
            tmp,
            shot_id: String::new(),
            key: "offline-placeholder",
            shut_down: false,
        };
        studio.ok(&["project", "new", "--slug", SLUG, "--title", "Spend Demo"]);
        let scenes = serde_json::json!([{
            "scene_id": "shot-alpha", "project_slug": SLUG, "title": "Alpha",
            "summary": "First shot", "acceptance_criteria": ["Sharp"],
            "start_ms": 0, "duration_ms": 4000, "status": "planned"
        }]);
        studio.ok(&["plan", "upsert", "--slug", SLUG, "--scenes-json", &scenes.to_string()]);
        studio.ok(&["flow", "init", "--slug", SLUG]);
        let manifest = studio.manifest();
        manifest["shots"][0]["shot_id"]
            .as_str()
            .unwrap()
            .clone_into(&mut studio.shot_id);
        studio
    }

    /// Takes the key from a fake `with-key` that lists `names`, instead of the environment.
    fn use_key_helper(&mut self, names: &str) {
        self.key = "";
        let path = self.tmp.path().join("bin/with-key");
        fs::write(
            &path,
            format!(
                "#!/bin/sh\nif [ \"$1\" = --list ]; then echo {names}; exit; fi\nexport \"$2=offline-placeholder\"\nshift 3\nexec \"$@\"\n"
            ),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn vault(&self) -> PathBuf {
        self.tmp.path().join("vault")
    }

    fn project(&self) -> PathBuf {
        self.vault().join("Projects/Active").join(SLUG)
    }

    fn output(&self) -> PathBuf {
        self.project()
            .join(format!("deliverables/flow-api-{}.mp4", self.shot_id))
    }

    fn run(&self, args: &[&str]) -> (bool, Value) {
        let path = std::env::join_paths(
            std::iter::once(self.tmp.path().join("bin"))
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_clipnic"));
        if !self.shut_down {
            cmd.env("CLIPNIC_TEST_VEO_IN_SERVICE", "1");
        }
        let out = cmd
            .arg("--vault")
            .arg(self.vault())
            .args(args)
            .env("CLIPNIC_SOCK", self.tmp.path().join("unused.sock"))
            .env("PATH", path)
            .env("FAKE_DIR", self.tmp.path())
            .env("HOME", self.tmp.path())
            .env("XDG_CONFIG_HOME", self.tmp.path())
            .env("GEMINI_API_KEY", self.key)
            .env_remove("GOOGLE_AI_API_KEY")
            .output()
            .unwrap();
        let body = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
            panic!("{args:?}: {e}: {}", String::from_utf8_lossy(&out.stderr))
        });
        (out.status.success(), body)
    }

    fn ok(&self, args: &[&str]) -> Value {
        let (ok, body) = self.run(args);
        assert!(ok, "{args:?}: {body}");
        body
    }

    fn manifest(&self) -> Value {
        serde_json::from_str(&fs::read_to_string(self.project().join("flow/shots.json")).unwrap())
            .unwrap()
    }

    fn edit_shot(&self, field: &str, value: Value) {
        let mut manifest = self.manifest();
        manifest["shots"][0][field] = value;
        fs::write(
            self.project().join("flow/shots.json"),
            manifest.to_string(),
        )
        .unwrap();
    }

    /// Requests a spend approval for the shot and approves it as the person in the window does.
    fn approve(&self, target: &str) -> String {
        let apr = self.ok(&[
            "approval", "request", "--slug", SLUG, "--action-class", "spend", "--target", target,
            "--cost-ceiling", "$1.00", "--blast-radius", "one clip", "--rollback-plan", "delete",
        ]);
        let id = apr["approval"]["approval_id"].as_str().unwrap().to_owned();
        self.ledger()
            .decide_approval(
                &id,
                ApprovalDecision::Approved,
                DecisionChannel::StudioUi,
                &ClientRequestId::generate(),
            )
            .unwrap();
        id
    }

    fn ledger(&self) -> Ledger {
        Ledger::open(&vh_vault::StudioVault::new(self.vault()).ledger_path()).unwrap()
    }

    fn approval(&self, id: &str) -> ApprovalRecord {
        self.ledger().get_approval(id).unwrap().unwrap()
    }

    fn generate(&self, approval_id: &str) -> (bool, Value) {
        self.run(&[
            "flow", "generate-api", "--slug", SLUG, "--shot-id", &self.shot_id, "--approval-id",
            approval_id,
        ])
    }

    /// Paid calls only. Everything else is a free read.
    fn calls(&self) -> usize {
        self.log().iter().filter(|l| l.starts_with("POST ")).count()
    }

    fn log(&self) -> Vec<String> {
        fs::read_to_string(self.tmp.path().join("calls"))
            .map_or_else(|_| Vec::new(), |s| s.lines().map(str::to_owned).collect())
    }

    fn fetch(&self) -> (bool, Value) {
        self.run(&["flow", "fetch", "--slug", SLUG])
    }

    fn records(&self) -> Vec<PathBuf> {
        fs::read_dir(self.project().join("flow/paid"))
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect()
    }

    /// Pays with an approval of its own, for the shot with this id, and waits this long.
    fn pay_for(&self, shot_id: &str, wait_sec: &str) -> Value {
        let id = self.approve(shot_id);
        self.run(&[
            "flow", "generate-api", "--slug", SLUG, "--shot-id", shot_id, "--approval-id", &id,
            "--wait-sec", wait_sec,
        ])
        .1
    }

    /// The only paid job on record.
    fn job(&self) -> (PathBuf, Value) {
        let mut found = self.records();
        assert_eq!(found.len(), 1, "{found:?}");
        let path = found.remove(0);
        let job = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        (path, job)
    }

    fn deliverables(&self) -> Vec<String> {
        fs::read_dir(self.project().join("deliverables"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect()
    }

    /// Pays for the shot and does not wait for the video.
    fn pay(&self) -> (String, Value) {
        let id = self.approve(&self.shot_id);
        let (ok, body) = self.run(&[
            "flow", "generate-api", "--slug", SLUG, "--shot-id", &self.shot_id, "--approval-id",
            &id, "--wait-sec", "0",
        ]);
        assert!(!ok && body["ok"] == false, "a paid call without a video is not ok: {body}");
        assert_eq!(body["status"], "paid_not_fetched", "{body}");
        (id, body)
    }

    fn assert_nothing_spent(&self, id: &str) {
        assert_eq!(self.calls(), 0, "the paid call must not start");
        assert_eq!(self.approval(id).consumed_at, None, "approval must stay usable");
    }
}

fn make_clip(path: &Path) {
    let status = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i"])
        .args(["testsrc2=size=160x90:rate=10:duration=1", "-pix_fmt", "yuv420p"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

#[test]
fn an_approved_unedited_shot_is_generated_once() {
    let studio = Studio::new("cp \"$FAKE_DIR/clip.mp4\" \"$out\"");
    make_clip(&studio.tmp.path().join("clip.mp4"));
    let target = format!("flow:{SLUG}:{}", studio.shot_id);
    let id = studio.approve(&target);
    // The title is never sent, so changing it does not need a new approval.
    studio.edit_shot("title", "Renamed".into());
    let (ok, body) = studio.generate(&id);
    assert!(ok, "{body}");
    assert_eq!(body["status"], "promoted");
    assert_eq!(studio.calls(), 1);
    assert!(studio.output().is_file());
    let left: Vec<_> = fs::read_dir(studio.output().parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(left.len(), 1, "no staged or kept copy is left behind: {left:?}");
    assert!(!studio.generate(&id).0, "an approval pays for one call only");
    assert_eq!(studio.calls(), 1);
}

/// The approval in the ledger is compared with what `curl` was given, not with what the code says
/// it would send. Both ways of getting the key build their own command, so both are checked.
#[test]
fn the_bytes_sent_are_the_bytes_that_were_approved() {
    for helper in [false, true] {
        let mut studio = Studio::new("cp \"$FAKE_DIR/clip.mp4\" \"$out\"");
        make_clip(&studio.tmp.path().join("clip.mp4"));
        if helper {
            studio.use_key_helper("GEMINI_API_KEY");
        }
        studio.edit_shot("prompt", "A \"quoted\" caf\u{e9}, $HOME; and\na second line".into());
        let id = studio.approve(&studio.shot_id);
        let (ok, body) = studio.generate(&id);
        assert!(ok, "{body}");
        let received = |name| fs::read_to_string(studio.tmp.path().join(name)).unwrap();
        let named = vh_core::action_hash_for(
            vh_core::ActionClass::Spend,
            &vh_core::ProjectSlug::parse(SLUG).unwrap(),
            &studio.shot_id,
        );
        let sent = format!("{}\n{}\n{}", named.to_hex(), received("url"), received("body"));
        assert_eq!(
            studio.approval(&id).action_hash,
            vh_core::ArtifactHash::of_slice(sent.as_bytes()),
            "helper: {helper}, sent: {sent}"
        );
    }
}

#[test]
fn editing_any_paid_field_after_approval_needs_a_new_approval() {
    for (field, value) in [
        ("prompt", Value::from("something nobody approved")),
        ("duration_sec", Value::from(8)),
        ("aspect_ratio", Value::from("9:16")),
        ("negative_prompt", Value::from("nothing")),
    ] {
        let studio = Studio::new("");
        studio.edit_shot("duration_sec", 4.into());
        studio.edit_shot("aspect_ratio", "16:9".into());
        let id = studio.approve(&studio.shot_id);
        studio.edit_shot(field, value);
        let (ok, body) = studio.generate(&id);
        assert!(!ok, "{field}: {body}");
        assert!(
            body["error"].as_str().unwrap().contains("edited or added after"),
            "{field}: {body}"
        );
        studio.assert_nothing_spent(&id);
    }
}

#[test]
fn an_existing_output_is_refused_before_paying() {
    let studio = Studio::new("cp \"$FAKE_DIR/clip.mp4\" \"$out\"");
    make_clip(&studio.tmp.path().join("clip.mp4"));
    let id = studio.approve(&studio.shot_id);
    fs::write(studio.output(), b"an earlier take").unwrap();
    let (ok, body) = studio.generate(&id);
    assert!(!ok, "{body}");
    studio.assert_nothing_spent(&id);
    assert_eq!(fs::read(studio.output()).unwrap(), b"an earlier take");
    // The same approval still works once the earlier take is moved away.
    fs::remove_file(studio.output()).unwrap();
    let (ok, body) = studio.generate(&id);
    assert!(ok, "{body}");
}

#[test]
fn what_would_waste_the_payment_is_refused_before_paying() {
    // Nothing can be saved here.
    let studio = Studio::new("");
    let id = studio.approve(&studio.shot_id);
    let folder = studio.output().parent().unwrap().to_owned();
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();
    let (ok, body) = studio.generate(&id);
    fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
    assert!(!ok, "{body}");
    studio.assert_nothing_spent(&id);
    // No key: neither in the environment nor in the helper.
    let mut studio = Studio::new("");
    studio.use_key_helper("SOME_OTHER_KEY");
    let id = studio.approve(&studio.shot_id);
    let (ok, body) = studio.generate(&id);
    assert!(!ok, "{body}");
    studio.assert_nothing_spent(&id);
    // Veo does not make 5 second clips.
    let studio = Studio::new("");
    studio.edit_shot("duration_sec", 5.into());
    let id = studio.approve(&studio.shot_id);
    let (ok, body) = studio.generate(&id);
    assert!(!ok, "{body}");
    studio.assert_nothing_spent(&id);
}

/// A fake `df` stands in for a drive that is nearly full, or whose space cannot be read.
#[test]
fn a_nearly_full_drive_is_refused_before_paying() {
    let studio = Studio::new("cp \"$FAKE_DIR/clip.mp4\" \"$out\"");
    make_clip(&studio.tmp.path().join("clip.mp4"));
    let id = studio.approve(&studio.shot_id);
    let df = studio.tmp.path().join("bin/df");
    let answer = |script: &str| {
        fs::write(&df, format!("#!/bin/sh\n{script}\n")).unwrap();
        fs::set_permissions(&df, fs::Permissions::from_mode(0o755)).unwrap();
    };
    for script in ["echo Avail; echo 1073741823", "exit 1", "echo Avail; echo unknown"] {
        answer(script);
        let (ok, body) = studio.generate(&id);
        assert!(!ok, "{script}: {body}");
        studio.assert_nothing_spent(&id);
    }
    // Exactly 1 GiB on the project's drive is enough, and the refusals did not use the approval.
    let project = studio.project();
    answer(&format!(
        "for last; do :; done\ncase \"$last\" in '{}'/*) echo Avail; echo 1073741824 ;; *) exit 1 ;; esac",
        project.display()
    ));
    let (ok, body) = studio.generate(&id);
    assert!(ok, "{body}");
}

#[test]
fn a_linked_shot_list_is_read_the_same_way_twice() {
    let studio = Studio::new("cp \"$FAKE_DIR/clip.mp4\" \"$out\"");
    make_clip(&studio.tmp.path().join("clip.mp4"));
    let list = studio.project().join("flow/shots.json");
    let real = studio.project().join("flow/real.json");
    fs::rename(&list, &real).unwrap();
    std::os::unix::fs::symlink(&real, &list).unwrap();
    let id = studio.approve(&studio.shot_id);
    let (ok, body) = studio.generate(&id);
    assert!(ok, "{body}");
}

#[test]
fn a_refusal_from_google_leaves_nothing_behind() {
    // curl exits with 22 when the server answers with an error, and with 7 when none is there.
    let error = r#"{"error":{"code":404,"message":"models/x is gone. AIzaFake /etc/x"}}"#;
    let refused = format!("echo '{error}' > \"$out\"; printf 404; exit 22");
    for (extra, expected) in [
        (refused.as_str(), "answered 404: models/x is gone. Google refused"),
        ("exit 7", "Nothing was sent"),
    ] {
        let studio = Studio::new(extra);
        let body = studio.pay_for(&studio.shot_id, "0");
        assert!(body["error"].as_str().unwrap().contains(expected), "{body}");
        assert_eq!(studio.calls(), 1);
        assert_eq!(studio.records(), Vec::<PathBuf>::new(), "{extra}");
        assert_eq!(studio.deliverables(), Vec::<String>::new(), "{extra}");
    }
}

/// After these Google may have accepted the job, so the record must stay and say so.
#[test]
fn a_call_without_a_clear_answer_stays_on_record() {
    for extra in ["printf 504; echo '{}' > \"$out\"; exit 22", "exit 28", "exit 52", "exit 56"] {
        let studio = Studio::new(extra);
        let body = studio.pay_for(&studio.shot_id, "0");
        assert_eq!(body["ok"], false, "{extra}: {body}");
        assert_eq!(studio.job().1["state"], "sent", "{extra}");
        // A second payment is refused, and the way out is named.
        let body = studio.pay_for(&studio.shot_id, "0");
        let error = body["error"].as_str().unwrap();
        assert!(error.contains("may have been paid") && error.contains("delete "), "{extra}: {body}");
        assert_eq!(studio.calls(), 1, "{extra}");
    }
}

/// Once the call was paid for, no failure on this side may cost the person what was received.
#[test]
fn a_paid_video_is_kept_when_it_cannot_be_published() {
    for (case, extra) in [
        (
            "output appeared during the call",
            "cp \"$FAKE_DIR/clip.mp4\" \"$out\"; echo other > \"$FAKE_OUTPUT\"",
        ),
        ("undecodable", "echo paid but damaged > \"$out\""),
        (
            "the connection broke after the video arrived",
            "cp \"$FAKE_DIR/clip.mp4\" \"$out\"; exit 18",
        ),
        (
            "an answer too long to read",
            "(printf '{\"name\":\"operations/paid-1\",\"x\":\"'; head -c 300000 /dev/zero | tr '\\0' a; printf '\"}') > \"$out\"",
        ),
    ] {
        let probe = Studio::new("");
        let output_rel = probe.output().strip_prefix(probe.tmp.path()).unwrap().to_owned();
        let studio = Studio::new(&extra.replace(
            "$FAKE_OUTPUT",
            &format!("$FAKE_DIR/{}", output_rel.display()),
        ));
        make_clip(&studio.tmp.path().join("clip.mp4"));
        let id = studio.approve(&studio.shot_id);
        let (ok, body) = studio.generate(&id);
        assert!(!ok, "{case}: {body}");
        assert_eq!(studio.calls(), 1, "{case}");
        let kept: Vec<PathBuf> = fs::read_dir(studio.output().parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().is_some_and(|e| e == "kept"))
            .collect();
        assert_eq!(kept.len(), 1, "{case}: the paid video is gone: {body}");
        assert!(fs::metadata(&kept[0]).unwrap().len() > 0, "{case}");
        let name = kept[0].file_name().unwrap().to_str().unwrap();
        assert!(body["error"].as_str().unwrap().contains(name), "{case}: {body}");
        // The record points at it, so that a fetch can still publish it.
        assert_eq!(studio.job().1["answer_file"], format!("deliverables/{name}"), "{case}");
    }
}

#[test]
fn the_command_line_asks_for_the_cost_too() {
    let studio = Studio::new("");
    let mut args = vec![
        "approval", "request", "--slug", SLUG, "--target", &studio.shot_id, "--blast-radius", "one clip",
        "--rollback-plan", "delete", "--action-class",
        "spend",
    ];
    let (ok, body) = studio.run(&args);
    assert!(!ok, "{body}");
    assert!(body["error"].as_str().unwrap().contains("cost ceiling"), "{body}");
    *args.last_mut().unwrap() = "publish";
    assert_eq!(studio.ok(&args)["approval"]["cost_ceiling"], "$0");
}

const OPERATION: &str = "models/veo-3.1-generate-preview/operations/op-1";

/// Answers as Google's Veo guide documents: the paid call returns only a name, the operation has
/// no `done` until the video exists, and the video's address redirects to another host. `$ready`
/// names a file that exists once the video is made, `poll` runs first when the operation is read.
fn google(poll: &str) -> Studio {
    let studio = Studio::new(&format!(
        r#"case "$url" in
*:predictLongRunning) printf '{{"name":"{OPERATION}"}}' > "$out" ;;
https://generativelanguage.googleapis.com/v1beta/{OPERATION})
  ready="$FAKE_DIR/ready"
  {poll}
  if [ -e "$ready" ]; then printf '{{"name":"{OPERATION}","done":true,"response":{{"@type":"t","generateVideoResponse":{{"generatedSamples":[{{"video":{{"uri":"https://generativelanguage.googleapis.com/v1beta/files/v:download?alt=media"}}}}]}}}}}}' > "$out"
  else printf '{{"name":"{OPERATION}","metadata":{{"@type":"t"}}}}' > "$out"; fi
  printf '200 ' ;;
*/files/v:download*) echo moved > "$out"; printf '302 https://storage.example/clip?sig=1' ;;
https://storage.example/clip*) cp "$FAKE_DIR/clip.mp4" "$out"; printf '200 ' ;;
*) exit 6 ;;
esac"#
    ));
    make_clip(&studio.tmp.path().join("clip.mp4"));
    studio
}

fn make_ready(studio: &Studio) {
    fs::write(studio.tmp.path().join("ready"), "").unwrap();
}

#[test]
fn a_paid_operation_is_recorded_and_its_video_fetched_for_free() {
    let studio = google("");
    let (id, body) = studio.pay();
    assert_eq!(body["operation_name"], OPERATION);
    assert!(body["message"].as_str().unwrap().starts_with("Paid, video not fetched yet"), "{body}");
    let (_, job) = studio.job();
    assert_eq!(job["operation_name"], OPERATION);
    assert_eq!(job["shot_id"], studio.shot_id.as_str());
    assert_eq!(job["approval_id"], id.as_str());
    assert_eq!(job["request_hash"], studio.approval(&id).action_hash.to_hex());
    assert!(job["sent_at"].as_str().unwrap().starts_with("20"), "{job}");
    assert_eq!(studio.deliverables(), Vec::<String>::new());

    // Asking for the same shot again must not pay again, and must not use the new approval.
    let second = studio.approve(&studio.shot_id);
    let (ok, body) = studio.generate(&second);
    assert!(!ok && body["error"].as_str().unwrap().contains("clipnic flow fetch"), "{body}");
    assert_eq!(studio.approval(&second).consumed_at, None);

    // Not made yet, then made. Each fetch is a new process, as after closing the terminal.
    let (ok, body) = studio.fetch();
    assert!(!ok, "{body}");
    assert_eq!(body["jobs"][0]["status"], "paid_not_fetched", "{body}");
    make_ready(&studio);
    let (ok, body) = studio.fetch();
    assert!(ok, "{body}");
    assert_eq!(body["jobs"][0]["status"], "promoted", "{body}");
    assert_eq!(
        fs::read(studio.output()).unwrap(),
        fs::read(studio.tmp.path().join("clip.mp4")).unwrap()
    );
    assert_eq!(studio.deliverables().len(), 1, "nothing staged is left");
    assert_eq!(studio.job().1["state"], "saved");
    assert_eq!(studio.calls(), 1, "one paid call in all");
    assert_eq!(studio.approval(&second).consumed_at, None, "fetching needs no approval");

    // The key goes to Google's API and not to the host it redirects to.
    let log = studio.log();
    let (last, google) = log.split_last().unwrap();
    assert_eq!(last, "GET nokey https://storage.example/clip?sig=1");
    assert!(google.iter().all(|l| l.contains(" key https://generativelanguage.googleapis.com/")), "{log:?}");

    // Nothing is left to do, and nothing is asked again.
    assert_eq!(studio.ok(&["flow", "fetch", "--slug", SLUG])["jobs"], serde_json::json!([]));
    assert_eq!(studio.log().len(), log.len());
}

#[test]
fn waiting_ends_when_the_video_is_ready() {
    // The first question fails, the second finds it. With one second to wait there are two.
    let studio = google("echo x >> \"$FAKE_DIR/polls\"; if [ $(wc -l < \"$FAKE_DIR/polls\") -ge 2 ]; then ready=/; else printf '503 '; exit 22; fi");
    let id = studio.approve(&studio.shot_id);
    let body = studio.ok(&[
        "flow", "generate-api", "--slug", SLUG, "--shot-id", &studio.shot_id, "--approval-id", &id,
        "--wait-sec", "1",
    ]);
    assert_eq!(body["status"], "promoted");
    assert!(studio.output().is_file());
}

/// The terminal is closed while the paid call runs. The answer still arrives, in a file that the
/// record written before the call points to.
#[cfg(target_os = "linux")]
#[test]
fn a_paid_operation_survives_clipnic_being_killed_during_the_call() {
    let studio = google("");
    let curl = studio.tmp.path().join("bin/curl");
    let honest = fs::read_to_string(&curl).unwrap();
    fs::write(
        &curl,
        honest.replace(
            "case \"$url\" in",
            "p=$$; while [ \"$(cat /proc/$p/comm)\" != clipnic ]; do p=$(awk '{print $4}' /proc/$p/stat); done; kill -9 $p\ncase \"$url\" in",
        ),
    )
    .unwrap();
    let id = studio.approve(&studio.shot_id);
    let args = ["flow", "generate-api", "--slug", SLUG, "--shot-id", &studio.shot_id];
    assert!(std::panic::catch_unwind(|| studio.run(&[&args[..], &["--approval-id", &id]].concat())).is_err());
    let (_, job) = studio.job();
    assert_eq!((&job["state"], &job["operation_name"]), (&"sent".into(), &Value::Null));
    let answer = studio.project().join(job["answer_file"].as_str().unwrap());
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
    while fs::metadata(&answer).map_or(0, |m| m.len()) < OPERATION.len() as u64 {
        assert!(std::time::Instant::now() < limit, "the answer never arrived");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    fs::write(&curl, honest).unwrap();
    // The approval is used up, and another one does not pay for the same shot again.
    let (ok, body) = studio.generate(&studio.approve(&studio.shot_id));
    assert!(!ok && body["error"].as_str().unwrap().contains("may have been paid"), "{body}");
    make_ready(&studio);
    let (ok, body) = studio.fetch();
    assert!(ok, "{body}");
    assert_eq!(studio.job().1["operation_name"], OPERATION);
    assert_eq!(studio.deliverables().len(), 1);
    assert_eq!(studio.calls(), 1);
}

#[test]
fn a_fetch_that_fails_loses_nothing_and_says_so() {
    let open = |studio: &Studio, case: &str, expected: &str| {
        let (ok, body) = studio.fetch();
        assert!(!ok, "{case}: {body}");
        let job = &body["jobs"][0];
        assert_eq!(job["status"], "paid_not_fetched", "{case}: {body}");
        assert!(job["error"].as_str().unwrap().contains(expected), "{case}: {body}");
    };
    for (case, poll, expected) in [
        ("refused", "echo '{}' > \"$out\"; printf '403 '; exit 22", "answered 403"),
        ("offline", "exit 7", "could not be reached"),
        ("overloaded", "printf '503 '; exit 22", "answered 503"),
        ("cut short", "printf '{\"done\":' > \"$out\"; printf '200 '; exit", "could not be read"),
        ("no address", "echo '{\"done\":true}' > \"$out\"; printf '200 '; exit", "names no video"),
        (
            "not https",
            "printf '{\"done\":true,\"response\":{\"generateVideoResponse\":{\"generatedSamples\":[{\"video\":{\"uri\":\"http://generativelanguage.googleapis.com/v\"}}]}}}' > \"$out\"; printf '200 '; exit",
            "not HTTPS",
        ),
    ] {
        let studio = google(&format!("if [ -e \"$FAKE_DIR/broken\" ]; then {poll}; fi"));
        studio.pay();
        fs::write(studio.tmp.path().join("broken"), "").unwrap();
        open(&studio, case, expected);
        assert_eq!(studio.deliverables(), Vec::<String>::new(), "{case}");
        // The same record works once Google answers properly.
        fs::remove_file(studio.tmp.path().join("broken")).unwrap();
        make_ready(&studio);
        assert!(studio.fetch().0, "{case}");
        assert_eq!(studio.calls(), 1, "{case}");
    }
    // A file in the way is not replaced, and Google is not asked for nothing.
    let studio = google("");
    studio.pay();
    make_ready(&studio);
    fs::write(studio.output(), "another take").unwrap();
    let asked = studio.log().len();
    open(&studio, "in the way", "already exists");
    assert_eq!(studio.log().len(), asked);
    assert_eq!(fs::read(studio.output()).unwrap(), b"another take");
    fs::remove_file(studio.output()).unwrap();
    // Neither is a nearly full drive filled up.
    let df = studio.tmp.path().join("bin/df");
    fs::write(&df, "#!/bin/sh\necho Avail; echo 1\n").unwrap();
    fs::set_permissions(&df, fs::Permissions::from_mode(0o755)).unwrap();
    open(&studio, "nearly full", "free disk space");
    assert_eq!(studio.log().len(), asked);
    fs::remove_file(&df).unwrap();
    // A video that does not decode is kept, not published, and the record knows where.
    let clip = studio.tmp.path().join("clip.mp4");
    fs::write(&clip, "damaged").unwrap();
    open(&studio, "damaged", "kept at");
    assert!(studio.deliverables().iter().all(|n| n.contains(".mp4.")), "{:?}", studio.deliverables());
    assert!(studio.project().join(studio.job().1["answer_file"].as_str().unwrap()).is_file());
    make_clip(&clip);
    assert!(studio.fetch().0);
}

#[test]
fn a_job_that_google_ended_without_a_video_is_closed() {
    for (answer, at, text) in [
        (r#"{"done":true,"error":{"message":"blocked"}}"#, "/answer/error/message", "blocked"),
        (
            r#"{"done":true,"response":{"generateVideoResponse":{"raiMediaFilteredReasons":["b"]}}}"#,
            "/answer/response/generateVideoResponse/raiMediaFilteredReasons/0",
            "b",
        ),
    ] {
        let studio =
            google(&format!("[ -e \"$ready\" ] && echo '{answer}' > \"$out\" && printf '200 ' && exit"));
        studio.pay();
        make_ready(&studio);
        let (ok, body) = studio.fetch();
        assert!(!ok, "{body}");
        assert_eq!(body["jobs"][0]["status"], "no_video", "{body}");
        let (_, job) = studio.job();
        assert_eq!((&job["state"], job.pointer(at)), (&Value::from("failed"), Some(&Value::from(text))));
        // The shot can be paid for again.
        fs::remove_file(studio.tmp.path().join("ready")).unwrap();
        studio.pay_for(&studio.shot_id, "0");
        assert_eq!(studio.calls(), 2);
    }
}

#[test]
fn only_a_job_that_can_still_arrive_stops_a_new_payment() {
    let studio = google("");
    studio.pay();
    let (path, mut job) = studio.job();
    // Two days after the call Google has deleted the video.
    job["sent_at"] = "2020-01-01T00:00:00Z".into();
    fs::write(&path, job.to_string()).unwrap();
    let pay_again = || {
        let id = studio.approve(&studio.shot_id);
        let args = ["flow", "generate-api", "--slug", SLUG, "--shot-id", &studio.shot_id, "--wait-sec", "0"];
        studio.run(&[&args[..], &["--approval-id", &id]].concat()).1
    };
    assert_eq!(pay_again()["status"], "paid_not_fetched");
    assert_eq!(studio.calls(), 2);
    // A record that cannot be read may stand for money already spent. The others still work.
    let pipe = path.with_file_name("pipe.json");
    assert!(Command::new("mkfifo").arg(&pipe).status().unwrap().success());
    fs::write(&path, "{").unwrap();
    let body = pay_again();
    assert!(body["error"].as_str().unwrap().contains("cannot be read"), "{body}");
    assert_eq!(studio.calls(), 2);
    make_ready(&studio);
    let (ok, body) = studio.fetch();
    let status: Vec<_> = body["jobs"].as_array().unwrap().iter().map(|j| &j["status"]).collect();
    assert!(!ok);
    assert_eq!(status, ["unreadable_record", "unreadable_record", "promoted"]);
}

struct Release(PathBuf);

impl Drop for Release {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

/// Runs `during` while the fake `curl` waits at the address that contains `at`.
fn while_curl_waits(studio: &Studio, at: &str, run: impl Fn() + Sync, during: impl FnOnce()) {
    let curl = studio.tmp.path().join("bin/curl");
    let plain = fs::read_to_string(&curl).unwrap();
    let wait = format!(
        "case \"$url\" in *{at}*) : > \"$FAKE_DIR/waits\"; while [ -e \"$FAKE_DIR/hold\" ]; do sleep 0.05; done ;; esac\ncase \"$url\" in"
    );
    let (hold, waits) = (studio.tmp.path().join("hold"), studio.tmp.path().join("waits"));
    let _ = fs::remove_file(&waits);
    fs::write(&hold, "").unwrap();
    fs::write(&curl, plain.replacen("case \"$url\" in", &wait, 1)).unwrap();
    std::thread::scope(|scope| {
        let slow = scope.spawn(&run);
        // Lets the other side go on also when `during` fails.
        let release = Release(hold);
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while !waits.exists() {
            assert!(std::time::Instant::now() < limit, "curl was never started");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        during();
        drop(release);
        slow.join().unwrap();
    });
    fs::write(&curl, plain).unwrap();
}

#[test]
fn two_at_once_do_not_disturb_each_other() {
    // A fetch and a second payment while the paid call runs.
    let studio = google("");
    let ids = [studio.approve(&studio.shot_id), studio.approve(&studio.shot_id)];
    let pay = |id: &str| {
        let args = ["flow", "generate-api", "--slug", SLUG, "--shot-id", &studio.shot_id, "--wait-sec", "0"];
        studio.run(&[&args[..], &["--approval-id", id]].concat()).1
    };
    while_curl_waits(&studio, "predictLongRunning", || drop(pay(&ids[0])), || {
        let (_, body) = studio.fetch();
        assert!(body["jobs"][0]["error"].as_str().unwrap().contains("already working"), "{body}");
        assert!(pay(&ids[1])["error"].as_str().unwrap().contains("still open"));
    });
    assert_eq!(studio.calls(), 1);
    // Two fetches.
    make_ready(&studio);
    let slow = || assert!(studio.fetch().0);
    while_curl_waits(&studio, "storage.example", slow, || {
        let (ok, body) = studio.fetch();
        assert!(!ok && body["jobs"][0]["error"].as_str().unwrap().contains("already working"), "{body}");
    });
    assert_eq!(studio.job().1["state"], "saved");
    assert_eq!(studio.deliverables().len(), 1);
}

/// Both find the way free, and only then does either go on. The fake `df` sees to that: it runs
/// after each look at the records, and its second run for a command is the last before paying.
#[test]
fn two_payments_started_together_pay_once() {
    let studio = google("");
    let df = studio.tmp.path().join("bin/df");
    let script = r#"#!/bin/sh
if ! mkdir "$FAKE_DIR/one-$PPID" 2>/dev/null; then
    mkdir "$FAKE_DIR/two-$PPID"; n=0
    while [ "$(ls -d "$FAKE_DIR"/two-* | wc -l)" -lt 2 ] && [ $n -lt 400 ]; do sleep 0.05; n=$((n+1)); done
fi
echo Avail; echo 99999999999
"#;
    fs::write(&df, script).unwrap();
    fs::set_permissions(&df, fs::Permissions::from_mode(0o755)).unwrap();
    std::thread::scope(|scope| {
        for _ in 0..2 {
            scope.spawn(|| studio.pay_for(&studio.shot_id, "0"));
        }
    });
    let second = |name: String| name.starts_with("two-");
    let names = fs::read_dir(studio.tmp.path()).unwrap();
    let met = names.filter(|e| second(e.as_ref().unwrap().file_name().into_string().unwrap()));
    assert_eq!(met.count(), 2, "both were about to pay");
    assert_eq!(studio.calls(), 1);
}

/// Stopped after the video moved and before the record was closed, as a kill or a full disk does.
#[test]
fn a_saved_video_with_an_open_record_is_recognized() {
    let studio = google("");
    studio.pay();
    make_ready(&studio);
    assert!(studio.fetch().0);
    let (path, mut job) = studio.job();
    job["state"] = "not-fetched".into();
    fs::write(&path, job.to_string()).unwrap();
    let asked = studio.log().len();
    let (ok, body) = studio.fetch();
    assert!(ok, "{body}");
    assert_eq!(studio.job().1["state"], "saved");
    assert_eq!(studio.log().len(), asked, "it is here already");
    let slug = vh_core::ProjectSlug::parse(SLUG).unwrap();
    assert_eq!(studio.ledger().list_artifacts(&slug).unwrap().len(), 1, "entered once");
}

/// The folder of the records becomes read-only while the paid call runs.
#[test]
fn an_operation_that_cannot_be_recorded_is_named_and_fetched_later() {
    let studio = google("");
    let paid = studio.project().join("flow/paid");
    let mode = |mode| fs::set_permissions(&paid, fs::Permissions::from_mode(mode)).unwrap();
    let id = studio.approve(&studio.shot_id);
    let args = ["flow", "generate-api", "--slug", SLUG, "--shot-id", &studio.shot_id, "--approval-id", &id];
    let call = || {
        let (ok, body) = studio.run(&args);
        assert!(!ok && body["error"].as_str().unwrap().contains(OPERATION), "{body}");
    };
    while_curl_waits(&studio, "predictLongRunning", call, || mode(0o555));
    mode(0o755);
    make_ready(&studio);
    let (ok, body) = studio.fetch();
    assert!(ok, "{body}");
    assert_eq!(studio.calls(), 1);
}

/// A record can be edited by anything that can write to the project.
#[test]
fn an_edited_record_cannot_touch_other_files() {
    for (field, name) in [
        ("answer_file", "PROJECT.md"),
        ("answer_file", "deliverables/../PROJECT.md"),
        ("answer_file", "deliverables/mine.mp4"),
        ("answer_file", "deliverables/mine.mp4.kept"),
        ("output", "deliverables/a\u{202e}b.mp4"),
        ("output", "PROJECT.md"),
    ] {
        let studio = google("");
        studio.pay();
        for file in ["mine.mp4", "mine.mp4.kept"] {
            fs::copy(studio.tmp.path().join("clip.mp4"), studio.project().join("deliverables").join(file)).unwrap();
        }
        let (path, mut job) = studio.job();
        job["operation_name"] = Value::Null;
        job[field] = name.into();
        fs::write(&path, job.to_string()).unwrap();
        let (ok, body) = studio.fetch();
        assert!(!ok, "{name}: {body}");
        assert_eq!(body["jobs"][0]["status"], "unreadable_record", "{name}: {body}");
        assert!(studio.project().join("PROJECT.md").is_file(), "{name}");
        assert_eq!(studio.deliverables().len(), 2, "{name}");
    }
}

#[test]
fn a_fetch_that_has_nothing_to_look_at_says_so() {
    let studio = google("");
    studio.pay();
    let (ok, body) = studio.run(&["flow", "fetch", "--slug", SLUG, "--shot-id", "typo"]);
    assert!(!ok && body["error"].as_str().unwrap().contains("no paid call for shot"), "{body}");
    studio.ok(&["project", "archive", "--slug", SLUG]);
    let (ok, body) = studio.fetch();
    assert!(!ok && body["error"].as_str().unwrap().contains("not among the active"), "{body}");
}

#[test]
fn a_prompt_too_long_to_send_does_not_use_the_approval() {
    let studio = google("");
    studio.edit_shot("prompt", "a".repeat(140_000).into());
    let id = studio.approve(&studio.shot_id);
    let (ok, body) = studio.generate(&id);
    assert!(!ok && body["error"].as_str().unwrap().contains("too long"), "{body}");
    studio.assert_nothing_spent(&id);
}

/// Remove this test when the paid call moves to a model that is in service.
#[test]
fn a_model_that_google_shut_down_is_refused_before_paying() {
    let mut studio = Studio::new("");
    let id = studio.approve(&studio.shot_id);
    studio.shut_down = true;
    // An approval from 0.2.2 covers the name only. It must not lead to a request for a new one.
    let slug = vh_core::ProjectSlug::parse(SLUG).unwrap();
    let spend = vh_core::ActionClass::Spend;
    let old = studio
        .ledger()
        .request_approval(
            &slug,
            spend,
            vh_core::action_hash_for(spend, &slug, &studio.shot_id),
            &studio.shot_id,
            "$1.00",
            "one clip",
            "delete",
            600,
            &ClientRequestId::generate(),
        )
        .unwrap()
        .approval_id;
    studio
        .ledger()
        .decide_approval(
            &old,
            ApprovalDecision::Approved,
            DecisionChannel::StudioUi,
            &ClientRequestId::generate(),
        )
        .unwrap();
    for id in [&id, &old] {
        let (ok, body) = studio.generate(id);
        assert!(!ok, "{body}");
        let error = body["error"].as_str().unwrap();
        for words in [
            "Google shut down veo-3.1-generate-preview",
            "on 22 October 2026",
            "Nothing was sent to Google. Nothing was charged, and no approval was used.",
        ] {
            assert!(error.contains(words), "{words}: {error}");
        }
        assert!(!error.contains("new approval"), "{error}");
        studio.assert_nothing_spent(id);
    }
    assert!(!studio.project().join("flow/paid").exists(), "no paid call is on record");
}

/// Nobody is asked to approve a cost for a video that cannot be made.
#[test]
fn a_shut_down_model_cannot_be_put_up_for_approval() {
    let mut studio = Studio::new("");
    studio.shut_down = true;
    let request = |target: &str| {
        studio.run(&[
            "approval", "request", "--slug", SLUG, "--action-class", "spend", "--target", target,
            "--cost-ceiling", "$1.00", "--blast-radius", "one clip", "--rollback-plan", "delete",
        ])
    };
    let scoped = format!("flow:{SLUG}:{}", studio.shot_id);
    for target in [studio.shot_id.as_str(), &scoped, "flow:spend-demo:unknown"] {
        let (ok, body) = request(target);
        assert!(!ok, "{target}: {body}");
        let error = body["error"].as_str().unwrap();
        assert!(error.contains("switched off") && error.contains("22 October 2026"), "{error}");
    }
    let slug = vh_core::ProjectSlug::parse(SLUG).unwrap();
    assert!(studio.ledger().list_approvals(&slug).unwrap().is_empty());
    let (ok, body) = request("music-license");
    assert!(ok, "other spending can still be requested: {body}");
}
