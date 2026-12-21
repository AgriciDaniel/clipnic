//! Production view model: turns `work/production.json` (written by `vh-produce`) into the
//! tiles and head line Studio shows, in words a person would use.

use vh_produce::{
    CHECK_UNIT_ID, Production, ProductionState, SOUND_UNIT_ID, UnitKind, UnitState, UnitStatus,
};

/// How often Studio re-reads `work/production.json` for the open project.
pub const PRODUCTION_POLL_MS: u64 = 1_000;

/// One tile of the production strip.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProductionTile {
    pub id: String,
    pub label: String,
    pub state: TileState,
    pub elapsed: String,
    pub last_step: Option<String>,
    /// Project-relative clip or audio, once the unit holds a good result.
    pub output: Option<String>,
    pub is_shot: bool,
    /// A redo note the production is carrying for this shot.
    pub fix: Option<String>,
}

/// The six states a person sees on a tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileState {
    Waiting,
    Making,
    Checking,
    Ready,
    NeedsFix,
    ToolProblem,
    Stopped,
}

impl TileState {
    pub fn from_unit(state: UnitState) -> Self {
        match state {
            UnitState::Queued => Self::Waiting,
            UnitState::Running => Self::Making,
            UnitState::Checking => Self::Checking,
            UnitState::Ok | UnitState::Cached => Self::Ready,
            UnitState::Blocked | UnitState::Failed => Self::NeedsFix,
            UnitState::EnvBroken => Self::ToolProblem,
            UnitState::Cancelled => Self::Stopped,
        }
    }

    pub fn words(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Making => "making",
            Self::Checking => "checking",
            Self::Ready => "ready",
            Self::NeedsFix => "needs a fix",
            Self::ToolProblem => "tool problem",
            Self::Stopped => "stopped",
        }
    }

    /// Whether the person can ask for a redo of this tile.
    pub fn can_redo(self) -> bool {
        !matches!(self, Self::Waiting | Self::Making | Self::Checking)
    }
}

/// "2:05" style duration, "0:00" for nothing.
pub fn clock(ms: u64) -> String {
    let secs = ms / 1_000;
    let (h, m, s) = (secs / 3_600, (secs / 60) % 60, secs % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// "shot-03" as a person would say it: "Shot 3". Ids without a number stay as they are.
pub fn shot_words(id: &str) -> String {
    if id.chars().any(|c| c.is_ascii_digit()) {
        shot_label(id, 0)
    } else {
        id.to_owned()
    }
}

fn shot_label(id: &str, index: usize) -> String {
    let digits: String = id.chars().filter(char::is_ascii_digit).collect();
    match digits.trim_start_matches('0') {
        "" if digits.is_empty() => format!("Shot {}", index + 1),
        "" => "Shot 0".to_owned(),
        n => format!("Shot {n}"),
    }
}

/// One tile per shot plus sound, in file order. The final check is not a tile; the head
/// line says when it runs.
pub fn tiles(production: &Production) -> Vec<ProductionTile> {
    let mut shot_index = 0;
    production
        .units
        .iter()
        .filter(|u| u.id != CHECK_UNIT_ID && u.kind != UnitKind::Check)
        .map(|u| {
            let is_shot = u.kind == UnitKind::Shot;
            let label = if u.id == SOUND_UNIT_ID || u.kind == UnitKind::Sound {
                "Sound".to_owned()
            } else {
                let l = shot_label(&u.id, shot_index);
                shot_index += 1;
                l
            };
            tile(u, label, is_shot)
        })
        .collect()
}

fn tile(u: &UnitStatus, label: String, is_shot: bool) -> ProductionTile {
    let state = TileState::from_unit(u.state);
    ProductionTile {
        id: u.id.clone(),
        label,
        state,
        elapsed: clock(u.elapsed_ms),
        last_step: u
            .error
            .clone()
            .filter(|_| matches!(state, TileState::NeedsFix | TileState::ToolProblem))
            .or_else(|| u.last_step.clone())
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty()),
        output: u.output.clone().filter(|_| state == TileState::Ready),
        is_shot,
        fix: u.fix.clone().filter(|f| !f.trim().is_empty()),
    }
}

/// Head line: what the production is doing, "3 of 6 shots ready" and the overall time.
pub fn head_line(production: &Production) -> (String, String) {
    let shots: Vec<&UnitStatus> = production
        .units
        .iter()
        .filter(|u| u.kind == UnitKind::Shot)
        .collect();
    let ready = shots.iter().filter(|u| u.state.is_good()).count();
    let doing = match production.state {
        ProductionState::Producing => "Making the shots",
        ProductionState::Assembling => "Putting the cut together",
        ProductionState::Checking => "Watching the cut for problems",
        ProductionState::Done => match production.verdict.as_deref() {
            Some("blocked") => "The check could not finish",
            Some("revise") => "Done, the check asks for changes",
            _ => "Done",
        },
        ProductionState::Failed => "Stopped with a problem",
        ProductionState::EnvBroken => "Stopped: a tool is not working",
        ProductionState::Cancelled => "Stopped",
        ProductionState::Stopped => "Stopped before it finished",
    };
    let shot_word = if shots.len() == 1 { "shot" } else { "shots" };
    (
        format!("{doing} · {ready} of {} {shot_word} ready", shots.len()),
        clock(production.elapsed_ms),
    )
}

/// The one chat message the studio adds when a production ends: ready to watch, or what
/// needs the person, with the checker's summary. `None` while it is still running.
pub fn finished_message(production: &Production) -> Option<String> {
    if production.state.is_live() {
        return None;
    }
    let clean = |s: &Option<String>| {
        s.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let mut summary = clean(&production.check_summary);
    let error = clean(&production.error);
    let needs: Vec<String> = tiles(production)
        .into_iter()
        .filter(|t| matches!(t.state, TileState::NeedsFix | TileState::ToolProblem))
        .map(|t| match t.last_step {
            Some(why) => format!("- {}: {why}", t.label),
            None => format!("- {} {}", t.label, t.state.words()),
        })
        .collect();
    let mut lines = vec![match production.state {
        ProductionState::Done if production.verdict.as_deref() == Some("blocked") => {
            let reason = summary.take().unwrap_or_else(|| "no summary was provided".to_owned());
            format!(
                "The video is made, but the check could not finish: {}. Please watch it before you export.",
                reason.trim_end_matches('.')
            )
        }
        ProductionState::Done if production.verdict.as_deref() == Some("revise") => {
            "The video is made, but the check asks for changes. Open Final check to see them."
                .to_owned()
        }
        ProductionState::Done => match clean(&production.output) {
            Some(out) => format!("The video is ready to watch: {out}"),
            None => "The video is ready to watch.".to_owned(),
        },
        ProductionState::Cancelled => "Making the shots was stopped.".to_owned(),
        ProductionState::Stopped => "Making the shots stopped before it finished. The ready shots are kept: \
             press Continue on the strip, or ask for it here, to make the rest."
            .to_owned(),
        ProductionState::EnvBroken => "Making the shots stopped: a tool is not working.".to_owned(),
        _ => "Making the shots stopped with a problem.".to_owned(),
    }];
    if let Some(e) = error {
        lines.push(e);
    }
    if !needs.is_empty() {
        lines.push("Needs you:".to_owned());
        lines.extend(needs);
    }
    if let Some(s) = summary {
        lines.push(format!("Checker: {s}"));
    }
    Some(lines.join("\n"))
}

/// A real owner of a production for tests: a child process holding the OS lock on
/// `work/produce.lock` with its pid in the file, as `vh-produce` does. Kill it to end it.
#[cfg(test)]
pub(crate) struct TestOwner {
    child: std::process::Child,
    pub pid: u32,
    pub start_ticks: Option<u64>,
}

#[cfg(test)]
impl TestOwner {
    pub(crate) fn hold(project_dir: &std::path::Path) -> Self {
        let work = project_dir.join("work");
        std::fs::create_dir_all(&work).expect("work");
        let lock = work.join("produce.lock");
        let _ = std::fs::remove_file(&lock);
        // exec keeps the pid (and its start time) while sleep inherits the locked descriptor.
        let child = std::process::Command::new("sh")
            .arg("-c")
            .arg("exec 9<>\"$1\"; flock -x 9; echo $$ > \"$1\"; exec sleep 120")
            .arg("sh")
            .arg(&lock)
            .stdin(std::process::Stdio::null())
            .spawn()
            .expect("owner");
        let pid = child.id();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while std::fs::read_to_string(&lock).ok().map(|s| s.trim().to_owned()) != Some(pid.to_string()) {
            assert!(std::time::Instant::now() < deadline, "test owner never took the lock");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let start_ticks = std::fs::read_to_string(format!("/proc/{pid}/stat"))
            .ok()
            .and_then(|s| {
                let rest = s.get(s.rfind(')')? + 1..)?.to_owned();
                rest.split_whitespace().nth(19)?.parse().ok()
            });
        Self { child, pid, start_ticks }
    }
}

#[cfg(test)]
impl Drop for TestOwner {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vh_produce::UnitStatus;

    fn production(units: Vec<UnitStatus>, state: ProductionState) -> Production {
        Production {
            schema_version: 1,
            production_id: "p1".to_owned(),
            slug: "film-x".to_owned(),
            state,
            pid: 1,
            pid_start_ticks: None,
            started_at: String::new(),
            finished_at: None,
            elapsed_ms: 125_000,
            engine: "agy".to_owned(),
            model: None,
            jobs: 2,
            round: 1,
            output: None,
            output_sha256: None,
            verdict: None,
            check_summary: None,
            anti_slideshow: None,
            error: None,
            notes: Vec::new(),
            phases: Vec::new(),
            units,
        }
    }

    fn unit(id: &str, kind: UnitKind, state: UnitState) -> UnitStatus {
        let mut u = UnitStatus::new(id, kind);
        u.state = state;
        u
    }

    #[test]
    fn finished_message_says_ready_or_what_needs_the_person() {
        let mut p = production(
            vec![unit("shot-01", UnitKind::Shot, UnitState::Ok)],
            ProductionState::Producing,
        );
        assert_eq!(finished_message(&p), None, "nothing while it runs");

        p.state = ProductionState::Done;
        p.verdict = Some("ship".to_owned());
        p.output = Some("work/out/film-x.mp4".to_owned());
        p.check_summary = Some("Clean cut, sound is even.".to_owned());
        let msg = finished_message(&p).expect("message");
        assert!(msg.starts_with("The video is ready to watch: work/out/film-x.mp4"), "{msg}");
        assert!(msg.contains("Checker: Clean cut, sound is even."), "{msg}");

        let mut bad = unit("shot-03", UnitKind::Shot, UnitState::Failed);
        bad.error = Some("the clip is 2 s too short".to_owned());
        p.units.push(bad);
        p.verdict = Some("revise".to_owned());
        let msg = finished_message(&p).expect("message");
        assert!(msg.contains("the check asks for changes"), "{msg}");
        assert!(msg.contains("- Shot 3: the clip is 2 s too short"), "{msg}");
        for word in ["EDL", "gate", "verdict", "revise", "_check"] {
            assert!(!msg.contains(word), "{word} in {msg}");
        }
    }

    #[test]
    fn opus_blocked_verdict_reaches_the_person() {
        let mut p = production(
            vec![unit("shot-01", UnitKind::Shot, UnitState::Ok)],
            ProductionState::Done,
        );
        p.verdict = Some("blocked".to_owned());
        p.output = Some("work/out/film-x.mp4".to_owned());
        p.check_summary = Some("Incomplete review. missing sheet-2.png".to_owned());
        let msg = finished_message(&p).expect("message");
        let (head, _) = head_line(&p);
        let parsed = crate::final_check::CheckVerdict::parse(
            r#"{"verdict":"blocked","summary":"Incomplete review.","shots":[]}"#,
        );
        assert!(
            !msg.starts_with("The video is ready to watch") && !head.starts_with("Done ·") && parsed.is_some(),
            "message={msg:?} head={head:?} parsed={parsed:?}"
        );
    }

    #[test]
    fn blocked_summary_appears_once_before_the_export_caution() {
        let mut p = production(vec![], ProductionState::Done);
        p.verdict = Some("blocked".into());
        p.check_summary = Some("Missing a sheet.".into());
        assert_eq!(finished_message(&p).unwrap(),
            "The video is made, but the check could not finish: Missing a sheet. Please watch it before you export.");
    }

    #[test]
    fn tiles_cover_shots_and_sound_in_plain_words() {
        let mut ready = unit("shot-03", UnitKind::Shot, UnitState::Ok);
        ready.output = Some("work/shots/shot-03/clip.mp4".to_owned());
        ready.elapsed_ms = 65_000;
        let mut broken = unit("shot-04", UnitKind::Shot, UnitState::EnvBroken);
        broken.error = Some("ffmpeg is missing".to_owned());
        broken.last_step = Some("render".to_owned());
        let p = production(
            vec![
                unit("shot-01", UnitKind::Shot, UnitState::Queued),
                unit("shot-02", UnitKind::Shot, UnitState::Running),
                ready,
                broken,
                unit("shot-05", UnitKind::Shot, UnitState::Failed),
                unit("shot-06", UnitKind::Shot, UnitState::Cached),
                unit(SOUND_UNIT_ID, UnitKind::Sound, UnitState::Checking),
                unit(CHECK_UNIT_ID, UnitKind::Check, UnitState::Queued),
            ],
            ProductionState::Producing,
        );
        let t = tiles(&p);
        assert_eq!(t.len(), 7, "the final check is not a tile");
        let words: Vec<&str> = t.iter().map(|x| x.state.words()).collect();
        assert_eq!(
            words,
            vec!["waiting", "making", "ready", "tool problem", "needs a fix", "ready", "checking"]
        );
        assert_eq!(t[0].label, "Shot 1");
        assert_eq!(t[6].label, "Sound");
        assert_eq!(t[2].elapsed, "1:05");
        assert_eq!(t[2].output.as_deref(), Some("work/shots/shot-03/clip.mp4"));
        assert_eq!(t[3].last_step.as_deref(), Some("ffmpeg is missing"));
        assert!(t[3].state.can_redo() && !t[1].state.can_redo());

        let (head, time) = head_line(&p);
        assert_eq!(head, "Making the shots · 2 of 6 shots ready");
        assert_eq!(time, "2:05");
    }

    #[test]
    fn production_file_is_read_through_the_library() {
        let tmp = tempfile::tempdir().expect("tmp");
        assert!(vh_produce::read_production(tmp.path()).expect("no file").is_none());
        std::fs::create_dir_all(tmp.path().join("work")).expect("work");
        let p = production(
            vec![unit("shot-01", UnitKind::Shot, UnitState::Ok)],
            ProductionState::Done,
        );
        std::fs::write(
            tmp.path().join(vh_produce::PRODUCTION_REL),
            serde_json::to_vec(&p).expect("json"),
        )
        .expect("write");
        let read = vh_produce::read_production(tmp.path())
            .expect("read")
            .expect("present");
        assert_eq!(head_line(&read).0, "Done · 1 of 1 shot ready");
    }
}
