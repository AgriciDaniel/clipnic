use std::fs::File;
use std::sync::Arc;

use gpui_kit as gpui;
use vh_mcp::StudioEventBus;
use vh_transcript::{
    TranscriptDoc, build_cues_2x42, parse_parakeet_words, read_transcript_files,
    write_transcript_files,
};
use vh_vault::StudioVault;

use crate::state::StudioApp;
use crate::theme::apply_studio_theme;

fn open_test_app(
    cx: &mut gpui::TestAppContext,
) -> (
    gpui::Entity<StudioApp>,
    &mut gpui::VisualTestContext,
    StudioVault,
    tempfile::TempDir,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        apply_studio_theme(true, None, cx);
    });
    let tmp = tempfile::tempdir().unwrap();
    let vault = StudioVault::new(tmp.path().to_owned());
    let bus = Arc::new(StudioEventBus::new());
    let v = vault.clone();
    let (view, cx_win) = cx.add_window_view(|window, cx| StudioApp::new(v, bus, window, cx));
    (view, cx_win, vault, tmp)
}

#[gpui::test]
fn gap_attack_app_caption_fixes_tears_transcript_set_and_skips_lock(
    cx: &mut gpui::TestAppContext,
) {
    let (view, win, vault, _tmp) = open_test_app(cx);
    view.update_in(win, |app, _, _| {
        let (slug, _) = app.seed_idea_project("TranscriptTear").unwrap();
        let work = vault.project_dir(&slug).join("work");
        let words = parse_parakeet_words(r#"{"words":[{"w":"herder","s":0,"e":0.8}]}"#).unwrap();
        let doc = TranscriptDoc {
            cues: build_cues_2x42(&words),
            words: words.clone(),
            applied_fixes: 0,
        };
        write_transcript_files(&work, &doc).unwrap();
        app.transcript_words = words;

        // Hold an exclusive lock on work/ from another handle; a well-behaved transcript writer
        // must serialize on work/ instead of overwriting captions.srt / captions.ass under it.
        let lock_holder = File::open(&work).unwrap();
        lock_holder.lock().unwrap();
        app.apply_caption_fixes_and_export();
        drop(lock_holder);

        let snap = read_transcript_files(&work).unwrap();
        // After apply_caption_fixes_and_export, captions.srt & captions.ass contain "Herdr",
        // while transcript.words.json, captions.vtt, and captions.remotion.json still say "herder".
        let srt_fixed = snap.srt.contains("Herdr");
        let ass_fixed = snap.ass.contains("Herdr");
        let words_fixed = snap.words_json.contains("Herdr");
        let vtt_fixed = snap.vtt.contains("Herdr");
        let remotion_fixed = snap.remotion_json.contains("Herdr");
        assert!(
            srt_fixed == words_fixed && ass_fixed == vtt_fixed && srt_fixed == remotion_fixed,
            "StudioApp::apply_caption_fixes_and_export left a torn transcript set (skipped write_transcript_files and work_dir lock): srt={srt_fixed} ass={ass_fixed} words={words_fixed} vtt={vtt_fixed} remotion={remotion_fixed}"
        );
    });
}

#[gpui::test]
fn caption_fixes_publish_all_formats_when_unlocked(cx: &mut gpui::TestAppContext) {
    let (view, win, vault, _tmp) = open_test_app(cx);
    view.update_in(win, |app, _, _| {
        let (slug, _) = app.seed_idea_project("CaptionPublish").unwrap();
        app.transcript_words =
            parse_parakeet_words(r#"{"words":[{"w":"herder","s":0,"e":0.8}]}"#).unwrap();
        app.apply_caption_fixes_and_export();
        let snap = read_transcript_files(&vault.project_dir(&slug).join("work")).unwrap();
        for text in [snap.words_json, snap.srt, snap.ass, snap.vtt, snap.remotion_json] {
            assert!(text.contains("Herdr"), "{text}");
        }
    });
}
