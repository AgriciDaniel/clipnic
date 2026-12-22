use super::{BackgroundJobEvent, JobQueue, redact_host_paths};
use std::path::{Path, PathBuf};
use std::sync::{
    Arc,
    atomic::{AtomicU8, Ordering},
};
use vh_core::{ClientRequestId, ConfinedPath, FrameAnnotation, ProjectSlug, SceneCard};
use vh_edl::{
    EdlError, ExportOptions, ExportPresetKind, export_kdenlive_mlt_in_project,
    export_timeline_interchange, render_timeline_with_guard, stage_delivery,
};
use vh_ledger::Ledger;
use vh_timeline::ProjectTimeline;
use vh_vault::StudioVault;

const RUNNING: u8 = 0;
const CANCELLED: u8 = 1;
const FINALIZING: u8 = 2;

#[derive(Clone, Default)]
pub struct ExportHandle(Arc<AtomicU8>);

impl ExportHandle {
    pub fn same_job(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub fn running(&self) -> bool {
        self.0.load(Ordering::SeqCst) == RUNNING
    }

    pub fn cancel(&self) -> bool {
        self.0
            .compare_exchange(RUNNING, CANCELLED, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
    }

    fn cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst) == CANCELLED
    }

    // Cancellation and publication compete for the same transition. Once a
    // link can be visible the UI cannot report a successful cancellation.
    fn finish(&self) -> Result<(), EdlError> {
        if self
            .0
            .compare_exchange(RUNNING, FINALIZING, Ordering::SeqCst, Ordering::SeqCst)
            == Err(CANCELLED)
        {
            return Err(EdlError::Io(std::io::ErrorKind::Interrupted.into()));
        }
        Ok(())
    }

    fn publish(&self, staged: &Path, dest: &Path) -> Result<(), EdlError> {
        self.finish()?;
        std::fs::hard_link(staged, dest)?;
        if let Some(parent) = dest.parent()
            && let Ok(dir) = std::fs::File::open(parent)
        {
            let _ = dir.sync_all();
        }
        Ok(())
    }
}

impl JobQueue {
    // Include cancelled workers still cleaning up after an immediate re-export.
    pub fn shutdown_exports(&mut self) {
        for (job, _) in &self.exports {
            job.cancel();
        }
        for (_, worker) in self.exports.drain(..) {
            let _ = worker.join();
        }
    }

    #[cfg(test)]
    pub fn exports_running(&self) -> bool {
        self.exports.iter().any(|(_, worker)| !worker.is_finished())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn spawn_timeline_export(
        &mut self,
        vault: StudioVault,
        slug: ProjectSlug,
        title: String,
        timeline: ProjectTimeline,
        opts: ExportOptions,
        scenes: Vec<SceneCard>,
        annotations: Vec<FrameAnnotation>,
    ) -> ExportHandle {
        let tx = self.tx.clone();
        let handle = ExportHandle::default();
        let job = handle.clone();
        let id = ulid::Ulid::new().to_string().to_ascii_lowercase();
        let label = format!(
            "Export {} for `{slug}` ({})",
            opts.preset.label(),
            &id[20..]
        );
        let guard = self.guard_config.clone();
        let worker = self.spawn_media_worker(move || {
            let _ = tx.send(BackgroundJobEvent::Started {
                label: label.clone(),
            });
            let render = || -> Result<(PathBuf, String), EdlError> {
                let proj_dir = vault.project_dir(&slug);
                let deliv_dir = proj_dir.join("deliverables");
                std::fs::create_dir_all(&deliv_dir)?;
                let fname = format!("export-{}.{}", &id[20..], opts.preset.extension());
                let output = ConfinedPath::new(&deliv_dir, Path::new(&fname))?;
                let path = output.as_path().to_owned();
                // Keep even decoded media private through the 4K loudness pass.
                let stage = tempfile::Builder::new()
                    .prefix(".vh-export-")
                    .tempdir_in(&deliv_dir)?;
                let dest = ConfinedPath::new(stage.path(), Path::new(&fname))?;
                if opts.preset == ExportPresetKind::ResolveFcpxml
                    || opts.preset == ExportPresetKind::OtioJson
                    || opts.preset == ExportPresetKind::KdenliveMlt
                {
                    let res = if opts.preset == ExportPresetKind::KdenliveMlt {
                        export_kdenlive_mlt_in_project(&title, &timeline, &proj_dir, &scenes, &dest)
                            .map(|result| result.path)
                    } else {
                        export_timeline_interchange(
                            &title,
                            &timeline,
                            &proj_dir,
                            &scenes,
                            &annotations,
                            opts.preset,
                            &dest,
                        )
                    };

                    res?;
                    job.publish(dest.as_path(), &path)?;
                    if opts.preset == ExportPresetKind::KdenliveMlt {
                        let sidecar = "kdenlive-capabilities.json";
                        if std::fs::hard_link(stage.path().join(sidecar), deliv_dir.join(sidecar))
                            .is_err()
                        {
                            return Ok((
                                path,
                                format!("Exported deliverables/{fname}. Could not save {sidecar}."),
                            ));
                        }
                    }
                    return Ok((path, format!("Exported deliverables/{fname}")));
                }
                let cancelled = || job.cancelled();
                let caption_lock = opts.burn_captions_ass.as_deref()
                    .map(vh_transcript::lock_transcript_parent)
                    .transpose()?;
                let (sha, probe) = render_timeline_with_guard(
                    &timeline,
                    &proj_dir,
                    &dest,
                    &opts,
                    &guard,
                    |p| {
                        if p < 1.0 {
                            let _ = tx.send(BackgroundJobEvent::ExportProgress(job.clone(), p));
                        }
                    },
                    &cancelled,
                )?;
                drop(caption_lock);
                let delivery = if opts.preset == ExportPresetKind::Youtube4kMaster {
                    Some(
                        stage_delivery(
                            &proj_dir,
                            &title,
                            &[(dest.as_path().to_owned(), sha)],
                            "Exported from Clipnic Export Studio.",
                            |copy| {
                                vh_produce::verify::measure_loudness_cancelable(copy, cancelled)
                                    .and_then(|(value, _)| value)
                            },
                        )
                        .map_err(|e| std::io::Error::other(format!("4K delivery failed: {e}")))?,
                    )
                } else {
                    None
                };
                job.publish(dest.as_path(), &path)?;
                if let Ok(mut ledger) = Ledger::open(&vault.ledger_path()) {
                    let _ = ledger.record_promoted_artifact(
                        &slug,
                        sha,
                        &format!("deliverables/{fname}"),
                        "timeline-export",
                        &probe,
                        "Kite (Delivery)",
                        &ClientRequestId::generate(),
                    );
                }

                let mut message = format!("Exported {fname} (sha256:{})", sha.short_hex());
                if let Some(delivery) = delivery {
                    let summary = delivery.publish().map_err(|e| {
                        std::io::Error::other(format!(
                            "Saved deliverables/{fname}, but delivery failed: {e}"
                        ))
                    })?;
                    if summary.has_unmeasured {
                        message.push_str(". Loudness was unmeasured.");
                    }
                }
                Ok((path, message))
            };
            // A cancelled run never emits a failure or completion that could
            // reset a replacement export, even for the same project.
            let event = match render() {
                Ok((path, message)) => BackgroundJobEvent::ExportFinished {
                    job,
                    slug,
                    path,
                    message,
                },
                Err(_) if job.finish().is_err() => BackgroundJobEvent::ExportCancelled { label },
                Err(e) => BackgroundJobEvent::ExportFailed {
                    job,
                    slug,
                    label,
                    error: redact_host_paths(&e.to_string()),
                },
            };
            let _ = tx.send(event);
        });
        self.exports.retain(|(_, thread)| !thread.is_finished());
        self.exports.push((handle.clone(), worker));
        handle
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn round2_studio_delivery_failure() {
        let dir = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(dir.path().to_owned());
        let slug = ProjectSlug::parse("delivery-failure").unwrap();
        let root = vault.scaffold_project_dirs(&slug).unwrap();
        fs::create_dir(root.join("HANDOFF.md")).unwrap();
        fs::copy(real_test_clip("short-real-2s.mp4"), root.join("source.mp4")).unwrap();
        let mut timeline = ProjectTimeline::default();
        timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
            "source.mp4".into(),
            "clip".into(),
            200,
        ));
        let mut queue = JobQueue::new();
        queue.spawn_timeline_export(
            vault,
            slug,
            "Test".into(),
            timeline,
            ExportOptions {
                preset: ExportPresetKind::Youtube4kMaster,
                ..Default::default()
            },
            vec![],
            vec![],
        );
        loop {
            match queue
                .rx
                .recv_timeout(std::time::Duration::from_secs(60))
                .unwrap()
            {
                BackgroundJobEvent::ExportFinished { message, .. } => panic!("{message}"),
                BackgroundJobEvent::ExportFailed { error, .. } => {
                    assert!(error.contains("delivery failed"), "{error}");
                    break;
                }
                _ => {}
            }
        }
        queue.shutdown_exports();
    }

    #[test]
    fn cancel_at_publication_never_exposes_partial_output() {
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("stage");
        let dest = dir.path().join("film.mp4");
        fs::write(&staged, b"partial").unwrap();
        let job = ExportHandle::default();
        assert!(job.cancel());
        assert!(job.publish(&staged, &dest).is_err());
        assert!(!dest.exists());

        fs::write(&staged, b"complete").unwrap();
        let finished = ExportHandle::default();
        finished.publish(&staged, &dest).unwrap();
        assert!(!finished.cancel());
        assert_eq!(fs::read(dest).unwrap(), b"complete");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn cancel_mid_export_reaps_only_a_removes_partial_and_b_finishes() {
        use std::time::{Duration, Instant};
        let dir = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(dir.path().to_owned());
        let mut queue = JobQueue::new();
        let mut start = |name: &str, seconds: u64| {
            let slug = ProjectSlug::parse(name).unwrap();
            let root = vault.scaffold_project_dirs(&slug).unwrap();
            assert!(
                std::process::Command::new("ffmpeg")
                    .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
                    .arg(format!("color=size=64x64:duration={seconds}:rate=30"))
                    .args(["-an", "-c:v", "mpeg4"])
                    .arg(root.join("source.mp4"))
                    .status()
                    .unwrap()
                    .success()
            );
            let mut timeline = ProjectTimeline::default();
            timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
                "source.mp4".into(),
                name.into(),
                seconds * 1000,
            ));
            let job = queue.spawn_timeline_export(
                vault.clone(),
                slug,
                name.into(),
                timeline,
                ExportOptions {
                    use_nvenc: false,
                    ..Default::default()
                },
                vec![],
                vec![],
            );
            (job, root.join("deliverables"))
        };
        let (a, first) = start("video-a", 30);
        let prior = first.join("previous.mp4");
        fs::write(&prior, b"previous").unwrap();
        let (b, second) = start("video-b", 4);
        // Match the actual render child by its output argument, never by a global name alone.
        let render = |folder: &Path| {
            fs::read_dir("/proc").unwrap().flatten().find_map(|entry| {
                let pid = entry.path();
                if fs::read(pid.join("comm")).ok()? != b"ffmpeg\n" {
                    return None;
                }
                let args = fs::read(pid.join("cmdline")).ok()?;
                let output = args.split(|byte| *byte == 0).rfind(|arg| !arg.is_empty())?;
                let path = Path::new(std::str::from_utf8(output).ok()?);
                (path.starts_with(folder)
                    && path.file_name()?.to_str()?.starts_with(".vh-stage-tl-")
                    && path.metadata().ok()?.len() > 0)
                    .then(|| (pid, path.to_owned()))
            })
        };
        let deadline = Instant::now() + Duration::from_secs(30);
        let (pid, partial) = loop {
            if let Some(child) = render(&first)
                && render(&second).is_some()
            {
                break child;
            }
            assert!(
                a.running() && b.running() && Instant::now() < deadline,
                "both renders must be live"
            );
            std::thread::sleep(Duration::from_millis(10));
        };
        assert!(a.cancel());
        let mut cancelled = false;
        let mut done = false;
        while !cancelled || !done {
            match queue
                .rx
                .recv_timeout(deadline.saturating_duration_since(Instant::now()))
                .unwrap()
            {
                BackgroundJobEvent::ExportCancelled { .. } => {
                    assert!(!pid.exists() && !partial.exists());
                    assert_eq!(fs::read_dir(&first).unwrap().count(), 1);
                    assert_eq!(fs::read(&prior).unwrap(), b"previous");
                    cancelled = true;
                }
                BackgroundJobEvent::ExportFinished { slug, path, .. } => {
                    assert_eq!(slug.as_str(), "video-b");
                    assert!(path.starts_with(&second) && path.is_file());
                    done = true;
                }
                BackgroundJobEvent::ExportFailed { error, .. } => panic!("{error}"),
                _ => {}
            }
        }
    }

    fn real_test_clip(name: &str) -> PathBuf {
        crate::jobs::fixtures::clip(name)
    }

    #[cfg(target_os = "linux")]
    fn ffmpeg_children_for_dir(folder: &Path) -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        let Ok(entries) = fs::read_dir("/proc") else {
            return found;
        };
        for entry in entries.flatten() {
            let pid_dir = entry.path();
            if fs::read(pid_dir.join("comm")).ok().as_deref() != Some(b"ffmpeg\n") {
                continue;
            }
            let Ok(args) = fs::read(pid_dir.join("cmdline")) else {
                continue;
            };
            let cmdline = args
                .split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .filter_map(|a| std::str::from_utf8(a).ok())
                .collect::<Vec<_>>()
                .join(" ");
            if cmdline.contains(&folder.to_string_lossy().to_string()) {
                found.push((pid_dir, cmdline));
            }
        }
        found
    }

    #[test]
    fn verify_cancel_racing_publish_tight_loop() {
        let clip = real_test_clip("short-real-2s.mp4");
        let expected_len = fs::metadata(&clip).unwrap().len();
        let dir = tempfile::tempdir().unwrap();
        let mut cancel_wins = 0usize;
        let mut publish_wins = 0usize;

        for i in 0..200 {
            let staged = dir.path().join(format!("staged-{i}.mp4"));
            let dest = dir.path().join(format!("final-{i}.mp4"));
            fs::copy(&clip, &staged).unwrap();
            let job = ExportHandle::default();
            let cancel_job = job.clone();
            let barrier = Arc::new(std::sync::Barrier::new(2));
            let b2 = barrier.clone();

            let racer = std::thread::spawn(move || {
                b2.wait();
                let mut won = false;
                for _ in 0..64 {
                    if cancel_job.cancel() {
                        won = true;
                        break;
                    }
                    std::hint::spin_loop();
                }
                won
            });

            barrier.wait();
            let pub_res = job.publish(&staged, &dest);
            let cancel_won = racer.join().unwrap();

            assert_ne!(
                pub_res.is_ok(),
                cancel_won,
                "iter {i}: mutual exclusion violated (pub={pub_res:?}, cancel={cancel_won})"
            );
            if cancel_won {
                cancel_wins += 1;
                assert!(!dest.exists(), "iter {i}: dest exists after cancel won");
            } else {
                publish_wins += 1;
                assert!(dest.is_file(), "iter {i}: dest missing after publish won");
                assert_eq!(fs::metadata(&dest).unwrap().len(), expected_len);
                assert!(vh_media::probe_duration_ms(&dest).unwrap() > 0);
            }
            let _ = fs::remove_file(&staged);
            let _ = fs::remove_file(&dest);
        }
        assert_eq!(cancel_wins + publish_wins, 200);
    }

    #[test]
    fn verify_cancel_racing_real_export_finalize() {
        use std::time::{Duration, Instant};

        let clip = real_test_clip("short-real-2s.mp4");
        let dir = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(dir.path().to_owned());
        let mut queue = JobQueue::new();
        let slug = ProjectSlug::parse("race-finalize").unwrap();
        let root = vault.scaffold_project_dirs(&slug).unwrap();
        fs::copy(&clip, root.join("source.mp4")).unwrap();

        let mut timeline = ProjectTimeline::default();
        timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
            "source.mp4".into(),
            "clip".into(),
            2000,
        ));
        let opts = ExportOptions {
            use_nvenc: false,
            ..Default::default()
        };

        // Measure baseline export duration for calibration.
        let t0 = Instant::now();
        let _baseline = queue.spawn_timeline_export(
            vault.clone(),
            slug.clone(),
            "race".into(),
            timeline.clone(),
            opts.clone(),
            vec![],
            vec![],
        );
        let baseline_path = loop {
            match queue.rx.recv_timeout(Duration::from_secs(60)).unwrap() {
                BackgroundJobEvent::ExportFinished { path, .. } => break path,
                BackgroundJobEvent::ExportFailed { error, .. } => {
                    panic!("baseline failed: {error}")
                }
                _ => {}
            }
        };
        let baseline_dur = t0.elapsed();
        let _ = fs::remove_file(&baseline_path);

        let fracs = [0.70, 0.80, 0.85, 0.90, 0.94, 0.97, 1.00, 1.03, 0.92, 0.96];
        let deliv_dir = root.join("deliverables");

        for (i, frac) in fracs.iter().enumerate() {
            // Ensure deliverables dir starts empty before each race.
            for entry in fs::read_dir(&deliv_dir).unwrap().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    let _ = fs::remove_dir_all(&p);
                } else {
                    let _ = fs::remove_file(&p);
                }
            }

            let job = queue.spawn_timeline_export(
                vault.clone(),
                slug.clone(),
                format!("race-{i}"),
                timeline.clone(),
                opts.clone(),
                vec![],
                vec![],
            );
            let racer_job = job.clone();
            let delay = Duration::from_secs_f64(baseline_dur.as_secs_f64() * frac);
            let done_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let done_racer = done_flag.clone();

            let racer = std::thread::spawn(move || {
                std::thread::sleep(delay);
                let mut cancel_won = false;
                while !done_racer.load(Ordering::SeqCst) {
                    if racer_job.cancel() {
                        cancel_won = true;
                        break;
                    }
                    std::thread::yield_now();
                }
                cancel_won
            });

            let outcome = loop {
                match queue.rx.recv_timeout(Duration::from_secs(60)).unwrap() {
                    BackgroundJobEvent::ExportCancelled { .. } => break None,
                    BackgroundJobEvent::ExportFinished { path, .. } => break Some(path),
                    BackgroundJobEvent::ExportFailed { error, .. } => {
                        panic!("race iter {i} failed unexpectedly: {error}");
                    }
                    _ => {}
                }
            };
            done_flag.store(true, Ordering::SeqCst);
            let cancel_won = racer.join().unwrap();

            let entries: Vec<PathBuf> = fs::read_dir(&deliv_dir)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .collect();
            for e in &entries {
                let name = e.file_name().unwrap().to_string_lossy();
                assert!(
                    !name.starts_with(".vh-export-") && !name.starts_with(".vh-stage-tl-"),
                    "iter {i}: leftover staging entry: {}",
                    e.display()
                );
            }

            match outcome {
                None => {
                    assert!(cancel_won, "iter {i}: ExportCancelled without cancel_won");
                    assert!(
                        entries.is_empty(),
                        "iter {i}: final file leaked after cancel: {entries:?}"
                    );
                }
                Some(path) => {
                    assert!(!cancel_won, "iter {i}: ExportFinished despite cancel_won");
                    assert!(path.is_file(), "iter {i}: finished path missing");
                    assert_eq!(entries.len(), 1);
                    let decoded = vh_media::verify_full_decode(&path)
                        .unwrap_or_else(|e| panic!("iter {i}: partial/corrupt output: {e}"));
                    assert_ne!(decoded.sha256().short_hex(), "");
                    assert!(vh_media::probe_duration_ms(&path).unwrap() > 0);
                }
            }
        }
    }

    #[test]
    fn verify_existing_destination_never_overwritten() {
        let clip = real_test_clip("short-real-2s.mp4");
        let dir = tempfile::tempdir().unwrap();
        let staged = dir.path().join("staged.mp4");
        let dest = dir.path().join("existing.mp4");
        let sentinel = b"DO-NOT-OVERWRITE-SENTINEL-BYTES";
        fs::copy(&clip, &staged).unwrap();
        fs::write(&dest, sentinel).unwrap();

        let job = ExportHandle::default();
        let err = job.publish(&staged, &dest).unwrap_err();
        match err {
            EdlError::Io(io_err) => {
                assert_eq!(io_err.kind(), std::io::ErrorKind::AlreadyExists);
            }
            other => panic!("expected AlreadyExists Io error, got {other:?}"),
        }
        assert_eq!(fs::read(&dest).unwrap(), sentinel);

        // Also test full render_timeline_cancelable against an existing destination path.
        let proj = dir.path().join("proj");
        let deliv = proj.join("deliverables");
        fs::create_dir_all(&deliv).unwrap();
        fs::copy(&clip, proj.join("source.mp4")).unwrap();
        let existing_final = deliv.join("existing-render.mp4");
        fs::write(&existing_final, sentinel).unwrap();
        let confined = ConfinedPath::new(&deliv, Path::new("existing-render.mp4")).unwrap();
        let mut timeline = ProjectTimeline::default();
        timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
            "source.mp4".into(),
            "clip".into(),
            2000,
        ));
        let opts = ExportOptions {
            use_nvenc: false,
            ..Default::default()
        };
        let render_err =
            vh_edl::render_timeline_cancelable(&timeline, &proj, &confined, &opts, |_| {}, &|| false)
                .unwrap_err();
        assert!(
            matches!(
                render_err,
                EdlError::Media(vh_media::MediaError::TargetExists(_))
            ),
            "expected TargetExists, got {render_err:?}"
        );
        assert_eq!(fs::read(&existing_final).unwrap(), sentinel);
    }

    #[test]
    fn verify_dropping_export_owner_mid_export() {
        use std::time::Duration;

        let clip = real_test_clip("short-real-2s.mp4");
        let dir = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(dir.path().to_owned());
        let mut queue = JobQueue::new();
        let slug = ProjectSlug::parse("drop-handle").unwrap();
        let root = vault.scaffold_project_dirs(&slug).unwrap();
        fs::copy(&clip, root.join("source.mp4")).unwrap();

        let mut timeline = ProjectTimeline::default();
        timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
            "source.mp4".into(),
            "clip".into(),
            2000,
        ));
        let opts = ExportOptions {
            use_nvenc: false,
            ..Default::default()
        };

        let handle = queue.spawn_timeline_export(
            vault.clone(),
            slug.clone(),
            "drop-test".into(),
            timeline,
            opts,
            vec![],
            vec![],
        );
        // The app owns the queue. UI listeners and progress events own disposable clones.
        let deliv_dir = root.join("deliverables");
        #[cfg(target_os = "linux")]
        {
            let deadline = std::time::Instant::now() + Duration::from_secs(30);
            while ffmpeg_children_for_dir(&deliv_dir).is_empty() {
                assert!(handle.running() && std::time::Instant::now() < deadline);
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        drop(handle);
        let rx = std::mem::replace(&mut queue.rx, std::sync::mpsc::channel().1);
        drop(queue);

        let outcome = loop {
            match rx.recv_timeout(Duration::from_secs(60)).unwrap() {
                BackgroundJobEvent::ExportCancelled { .. } => break "cancelled".to_owned(),
                BackgroundJobEvent::ExportFinished { path, .. } => {
                    break format!("finished:{}", path.display());
                }
                BackgroundJobEvent::ExportFailed { error, .. } => break format!("failed:{error}"),
                _ => {}
            }
        };

        assert_eq!(outcome, "cancelled");
        assert_eq!(fs::read_dir(&deliv_dir).unwrap().count(), 0);
        let final_files: Vec<PathBuf> = fs::read_dir(&deliv_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                !p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
            })
            .collect();
        assert!(
            final_files.is_empty(),
            "dropping the export owner mid-export still published final file (outcome={outcome}, files={final_files:?})"
        );
    }

    use gpui_kit::gpui;
    #[gpui::test]
    fn w4r2_studio_exports_edited_cut(cx: &mut gpui::TestAppContext) {
        use crate::{StudioApp, StudioEventBus, apply_studio_theme};
        use std::time::{Duration, Instant};
        cx.update(|cx| {
            gpui_kit::init(cx);
            apply_studio_theme(true, None, cx);
        });
        let tmp = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(tmp.path().to_owned());
        let (view, win) = cx.add_window_view(|window, cx| {
            StudioApp::new(vault.clone(), Arc::new(StudioEventBus::new()), window, cx)
        });
        let slug = view.update_in(win, |app, _, _| {
            app.create_new_project();
            let slug = app.selected_slug.clone().unwrap();
            let proj_dir = vault.project_dir(&slug);
            for name in ["a.mp4", "b.mp4", "c.mp4"] {
                std::fs::write(proj_dir.join(name), b"source").unwrap();
                app.timeline_history
                    .apply_ops(
                        "Studio",
                        "Add",
                        &[vh_timeline::TimelineOp::AddClip {
                            asset_path: name.into(),
                            label: name.into(),
                            duration_ms: 3000,
                            insert_at: None,
                        }],
                    )
                    .unwrap();
            }
            let id_a = app.timeline_history.current.timeline.video_clips[0]
                .clip_id
                .clone();
            let id_b = app.timeline_history.current.timeline.video_clips[1]
                .clip_id
                .clone();
            let id_c = app.timeline_history.current.timeline.video_clips[2]
                .clip_id
                .clone();
            // Edit cut: delete b.mp4, reorder c.mp4 before a.mp4, trim c.mp4 to [1000..2500],
            // retime c.mp4 to 2.0x speed, and add a 500ms Dissolve transition on a.mp4.
            app.timeline_history
                .apply_ops(
                    "Studio",
                    "Edit cut",
                    &[
                        vh_timeline::TimelineOp::DeleteClip {
                            clip_id: id_b,
                            ripple: true,
                        },
                        vh_timeline::TimelineOp::ReorderClip {
                            from_idx: 1,
                            to_idx: 0,
                        },
                        vh_timeline::TimelineOp::TrimClip {
                            clip_id: id_c.clone(),
                            source_in_ms: 1000,
                            source_out_ms: 2500,
                        },
                        vh_timeline::TimelineOp::SetAudio {
                            clip_id: id_c,
                            speed: 2.0,
                            gain_db: 0.0,
                            fade_in_ms: 0,
                            fade_out_ms: 0,
                            muted: false,
                        },
                        vh_timeline::TimelineOp::SetTransition {
                            clip_id: id_a,
                            kind: vh_timeline::TransitionKind::Dissolve,
                            duration_ms: 500,
                        },
                    ],
                )
                .unwrap();
            slug
        });

        let run_export = |view: &gpui::Entity<StudioApp>,
                          win: &mut gpui::VisualTestContext,
                          tag: &str,
                          trigger: fn(&mut StudioApp)|
         -> String {
            view.update_in(win, |app, _, _| {
                trigger(app);
                assert!(app.export_in_progress, "{tag}: {:?}", app.status_notice);
            });
            let deadline = Instant::now() + Duration::from_secs(20);
            while view.update_in(win, |app, _, _| {
                app.tick_background();
                app.export_in_progress
            }) {
                assert!(Instant::now() < deadline, "{tag}");
                std::thread::sleep(Duration::from_millis(20));
            }
            view.update_in(win, |app, _, _| {
                assert!(app.export_result, "{tag}: {:?}", app.export_error);
                let path = &app.last_exports[&slug];
                std::fs::read_to_string(path).unwrap()
            })
        };

        let files_fcpxml = run_export(
            &view,
            win,
            "files-fcpxml",
            StudioApp::trigger_export_nle_fcpxml,
        );
        let modal_fcpxml = run_export(&view, win, "modal-fcpxml", |app| {
            app.open_export_modal();
            app.selected_export_preset = vh_edl::ExportPresetKind::ResolveFcpxml;
            app.trigger_timeline_export();
        });
        // Parity: Files inspector FCPXML matches Export modal FCPXML byte-for-byte.
        assert_eq!(files_fcpxml, modal_fcpxml);
        // Trims, order, and removed clip are preserved.
        assert!(!files_fcpxml.contains("b.mp4"));
        assert!(files_fcpxml.find("c.mp4").unwrap() < files_fcpxml.find("a.mp4").unwrap());
        assert!(files_fcpxml.contains("<timeMap"));
        assert!(files_fcpxml.contains("<transition"));
        let files_otio = run_export(&view, win, "files-otio", StudioApp::trigger_export_nle_otio);
        let modal_otio = run_export(&view, win, "modal-otio", |app| {
            app.open_export_modal();
            app.selected_export_preset = vh_edl::ExportPresetKind::OtioJson;
            app.trigger_timeline_export();
        });
        // Parity: Files inspector OTIO matches Export modal OTIO byte-for-byte.
        assert_eq!(files_otio, modal_otio);
        let json: serde_json::Value = serde_json::from_str(&files_otio).unwrap();
        let children = json["tracks"]["children"][0]["children"]
            .as_array()
            .unwrap();
        assert_eq!(children.len(), 3);
        assert_eq!(children[0]["name"], "c.mp4");
        assert_eq!(children[0]["source_range"]["start_time"]["value"], 30.0);
        assert_eq!(children[0]["effects"][0]["time_scalar"], 2.0);
        assert_eq!(children[1]["OTIO_SCHEMA"], "Transition.1");
        assert_eq!(children[2]["name"], "a.mp4");
    }
    #[test]
    fn kdenlive_sidecar_collision_preserves_existing_file_and_reports_success() {
        let dir = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(dir.path().to_owned());
        let slug = ProjectSlug::parse("sidecar").unwrap();
        let root = vault.scaffold_project_dirs(&slug).unwrap();
        fs::copy(real_test_clip("short-real-2s.mp4"), root.join("source.mp4")).unwrap();
        let sidecar = root.join("deliverables/kdenlive-capabilities.json");
        fs::write(&sidecar, b"existing").unwrap();
        let mut timeline = ProjectTimeline::default();
        timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
            "source.mp4".into(),
            "clip".into(),
            2000,
        ));
        let mut queue = JobQueue::new();
        let handle = queue.spawn_timeline_export(
            vault,
            slug,
            "sidecar".into(),
            timeline,
            ExportOptions {
                preset: ExportPresetKind::KdenliveMlt,
                ..Default::default()
            },
            vec![],
            vec![],
        );
        loop {
            match queue
                .rx
                .recv_timeout(std::time::Duration::from_secs(30))
                .unwrap()
            {
                BackgroundJobEvent::Started { .. } => {}
                BackgroundJobEvent::ExportFinished {
                    job, path, message, ..
                } => {
                    assert!(job.same_job(&handle));
                    assert!(path.is_file() && message.contains("kdenlive-capabilities.json"));
                    assert_eq!(fs::read(&sidecar).unwrap(), b"existing");
                    break;
                }
                BackgroundJobEvent::ExportFailed { error, .. } => panic!("{error}"),
                _ => panic!("unexpected export event"),
            }
        }
    }

    #[ignore = "subprocess fixture for the SIGKILL tests"]
    #[test]
    fn helper_run_export_for_kill_test() {
        use std::time::Duration;
        let vault_path = PathBuf::from(std::env::var("CLIPNIC_KILL_TEST_VAULT").unwrap());
        let slug = ProjectSlug::parse(&std::env::var("CLIPNIC_KILL_TEST_SLUG").unwrap()).unwrap();
        let vault = StudioVault::new(vault_path);
        let mut queue = JobQueue::new();
        let mut timeline = ProjectTimeline::default();
        timeline.video_clips.push(vh_timeline::VideoTrackClip::new(
            "source.mp4".into(),
            "clip".into(),
            6000,
        ));
        let _handle = queue.spawn_timeline_export(
            vault,
            slug,
            "kill-helper".into(),
            timeline,
            ExportOptions {
                use_nvenc: false,
                ..Default::default()
            },
            vec![],
            vec![],
        );
        std::thread::sleep(Duration::from_secs(120));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn verify_killed_process_tree_mid_export_leaves_no_final_file() {
        check_killed_export(false);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn verify_parent_only_sigkill_stops_ffmpeg() {
        check_killed_export(true);
    }

    #[cfg(target_os = "linux")]
    fn check_killed_export(parent_only: bool) {
        use std::time::{Duration, Instant};

        let clip = real_test_clip("short-real-6s.mp4");
        let dir = tempfile::tempdir().unwrap();
        let vault = StudioVault::new(dir.path().to_owned());
        let slug = ProjectSlug::parse("kill-tree").unwrap();
        let root = vault.scaffold_project_dirs(&slug).unwrap();
        fs::copy(&clip, root.join("source.mp4")).unwrap();
        let deliv_dir = root.join("deliverables");

        let exe = std::env::current_exe().unwrap();
        let mut child = std::process::Command::new(exe)
            .args([
                "--exact",
                "jobs::export::tests::helper_run_export_for_kill_test",
                "--ignored",
                "--nocapture",
            ])
            .env("CLIPNIC_KILL_TEST_VAULT", dir.path())
            .env("CLIPNIC_KILL_TEST_SLUG", slug.as_str())
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();

        let deadline = Instant::now() + Duration::from_secs(30);
        let ffmpeg_pid = loop {
            let children = ffmpeg_children_for_dir(&deliv_dir);
            if let Some((pid_dir, _)) = children.first() {
                break pid_dir.file_name().unwrap().to_string_lossy().into_owned();
            }
            if Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                panic!("helper did not spawn ffmpeg in time");
            }
            std::thread::sleep(Duration::from_millis(20));
        };

        // In the tree case signal FFmpeg before parent death can release its PID.
        if !parent_only {
            let _ = std::process::Command::new("kill")
                .args(["-9", &ffmpeg_pid])
                .status();
        }
        child.kill().unwrap();
        let wait_gone = Instant::now() + Duration::from_secs(if parent_only { 2 } else { 5 });
        child.wait().unwrap();
        if parent_only {
            std::thread::sleep(wait_gone.saturating_duration_since(Instant::now()));
        }
        while !ffmpeg_children_for_dir(&deliv_dir).is_empty() {
            assert!(
                Instant::now() < wait_gone,
                "ffmpeg still alive after SIGKILL"
            );
            std::thread::sleep(Duration::from_millis(20));
        }

        // Confirm NO file exists under a final export name in deliverables/.
        let final_files: Vec<PathBuf> = fs::read_dir(&deliv_dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                !p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with('.'))
            })
            .collect();
        assert!(
            final_files.is_empty(),
            "killed export left final file(s): {final_files:?}"
        );
    }
    #[cfg(target_os = "linux")]
    #[test]
    fn adversarial_pdeathsig_when_spawning_thread_exits() {
        // The requesting worker exits before the child finishes.
        let mut child = std::thread::spawn(|| {
            let mut cmd = std::process::Command::new("sleep");
            cmd.arg("1");
            vh_media::spawn_media_child(&mut cmd).expect("spawn sleep")
        })
        .join()
        .expect("join requesting thread");

        let status = child.wait().expect("reap sleep");
        assert!(status.success(), "child died after worker exit: {status:?}");
    }
}
