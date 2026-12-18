use super::*;
use serde_json::{Value, json};
use vh_timeline::{AudioTrackClip, CaptionClip, TimelineScene, VideoTrackClip};

#[test]
fn caption_clock_and_layout() {
    let cue = CaptionClip {
        cue_id: "cue".into(),
        start_ms: 3_723_450,
        end_ms: 3_724_450,
        text: "Hello".into(),
    };
    for (w, h, font, x, y) in [
        (1080, 1920, "60", "65", "269"),
        (1920, 1080, "52", "115", "81"),
    ] {
        let doc = captions::render_timeline_captions_ass(std::slice::from_ref(&cue), w, h).unwrap();
        let style: Vec<_> = doc
            .lines()
            .find_map(|l| l.strip_prefix("Style: "))
            .unwrap()
            .split(',')
            .collect();
        assert_eq!(style[2], font);
        assert_eq!(&style[19..22], &[x, x, y]);
        assert_eq!(
            doc.lines().last(),
            Some("Dialogue: 0,1:02:03.45,1:02:04.45,Default,,0,0,0,,Hello")
        );
    }
}

#[test]
fn audio_windows_follow_cumulative_frame_boundaries() {
    // Represent 30000/1001 fps with 1001 ticks per frame in the integer timebase.
    let mut sum = 0;
    for (i, boundary) in [1602, 3203, 4805, 6406, 8008].into_iter().enumerate() {
        sum += samples_for_frames(i as u64 * 1001, 1001, 30000);
        assert_eq!(sum, boundary);
        assert_eq!(sum, samples_for_frames(0, (i as u64 + 1) * 1001, 30000));
    }
    // At 29 fps the ends of frames 3, 6 and 9 round to 4966, 9931 and 14897.
    let mut timeline = ProjectTimeline {
        fps: 29,
        video_clips: ["a", "b", "c"]
            .map(|id| VideoTrackClip::new(format!("{id}.mp4").into(), id.into(), 100))
            .into(),
        ..Default::default()
    };
    for muted in [false, true] {
        let mut a1 = vh_timeline::TrackState::new("A1");
        a1.muted = muted;
        timeline.tracks = vec![a1];
        let graph = build_timeline_filter_graph_with_probe(
            &timeline,
            &[true, false, true],
            &ExportOptions::default(),
        )
        .unwrap();
        let legs: Vec<_> = graph
            .split(';')
            .filter_map(|chain| chain.split_once("atrim=end_sample=").map(|(_, tail)| tail))
            .filter(|tail| {
                tail.ends_with("[a0]") || tail.ends_with("[a1]") || tail.ends_with("[a2]")
            })
            .collect();
        assert_eq!(legs, ["4966[a0]", "4965[a1]", "4966[a2]"]);
    }
}

fn scene(start_ms: u64) -> vh_core::SceneCard {
    vh_core::SceneCard {
        scene_id: "hook".into(),
        project_slug: vh_core::ProjectSlug::parse("demo").unwrap(),
        title: "Hook".into(),
        summary: String::new(),
        acceptance_criteria: vec![],
        start_ms,
        duration_ms: 1000,
        status: vh_core::SceneStatus::Approved,
    }
}

#[test]
fn handoff_links_source_ranges_and_markers() {
    let tmp = tempfile::tempdir().unwrap();
    let edl = EditDecisionList {
        clips: [("a", 2., 5.), ("b", 1., 3.)]
            .into_iter()
            .map(|(id, start, end)| TimelineClip {
                clip_id: id.into(),
                source_path: tmp.path().join(format!("{id}.mp4")),
                label: id.into(),
                video_in_sec: start,
                video_out_sec: end,
                audio_in_sec: start,
                audio_out_sec: end,
            })
            .collect(),
        ..Default::default()
    };
    let scenes = [scene(500)];
    let note = vh_core::FrameAnnotation {
        annotation_id: "note".into(),
        project_slug: scenes[0].project_slug.clone(),
        artifact_sha256: None,
        frame_ms: 500,
        x_norm: 0.5,
        y_norm: 0.5,
        note: "Cut".into(),
        status: vh_core::AnnotationStatus::Open,
        created_at: String::new(),
    };
    let dest = |name: &str| ConfinedPath::new(tmp.path(), Path::new(name)).unwrap();
    let xml = std::fs::read_to_string(
        export_fcpxml_1_10("Demo", &edl, &scenes, &[note], &dest("demo.fcpxml")).unwrap(),
    )
    .unwrap();
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap();
    let nodes = |tag: &str| {
        doc.descendants()
            .filter(|n| n.has_tag_name(tag))
            .collect::<Vec<_>>()
    };
    let assets = nodes("asset");
    let clips = nodes("asset-clip");
    assert_eq!((assets.len(), clips.len()), (2, 2));
    assert_eq!(
        nodes("sequence")[0].attribute("duration").unwrap(),
        "15000/3000s"
    );
    let otio: Value = serde_json::from_slice(
        &std::fs::read(export_otio_json("Demo", &edl, &scenes, &dest("demo.otio")).unwrap())
            .unwrap(),
    )
    .unwrap();
    let track = &otio["tracks"]["children"][0];
    let children = track["children"].as_array().unwrap();
    assert_eq!(children.len(), 2);
    let time = |value: f64| json!({"OTIO_SCHEMA":"RationalTime.1","rate":30.0,"value":value});
    for (i, id, start, offset, dur, first, count) in [
        (0, "r2", "6000/3000s", "0/3000s", "9000/3000s", 60., 90.),
        (1, "r3", "3000/3000s", "9000/3000s", "6000/3000s", 30., 60.),
    ] {
        let asset = assets[i];
        let clip = clips[i];
        assert_eq!(asset.attribute("id").unwrap(), id);
        assert_eq!(asset.attribute("duration").unwrap(), dur);
        assert_eq!(
            clip.attribute("ref").unwrap(),
            asset.attribute("id").unwrap()
        );
        assert_eq!(
            (
                clip.attribute("start").unwrap(),
                clip.attribute("offset").unwrap(),
                clip.attribute("duration").unwrap()
            ),
            (start, offset, dur)
        );
        let url = format!("file://{}", edl.clips[i].source_path.display());
        assert_eq!(
            asset
                .first_element_child()
                .unwrap()
                .attribute("src")
                .unwrap(),
            url
        );
        assert_eq!(children[i]["media_reference"]["target_url"], url);
        let range = &children[i]["source_range"];
        assert_eq!(range["start_time"], time(first));
        assert_eq!(range["duration"], time(count));
    }
    for tag in ["chapter-marker", "marker"] {
        let markers = nodes(tag);
        assert_eq!(markers.len(), 1);
        assert_eq!(markers[0].parent(), Some(clips[0]));
        assert_eq!(markers[0].attribute("start").unwrap(), "1500/3000s");
    }
    assert_eq!(track["markers"][0]["marked_range"]["start_time"], time(15.));
}

#[test]
fn kdenlive_bed_gap_and_guide_identity() {
    let tmp = tempfile::tempdir().unwrap();
    let timeline = ProjectTimeline {
        fps: 30,
        audio_tracks: [0, 3000]
            .map(|start_ms| AudioTrackClip {
                track_id: format!("bed-{start_ms}"),
                asset_path: "music.wav".into(),
                label: "Bed".into(),
                start_ms,
                duration_ms: 1000,
                gain_db: 0.,
                duck_under_voice: false,
                muted: false,
            })
            .into(),
        scenes: [0, 3000]
            .map(|start_ms| TimelineScene {
                scene_id: format!("scene-{start_ms}"),
                title: "Hook".into(),
                start_ms,
                duration_ms: 1000,
                notes: String::new(),
            })
            .into(),
        ..Default::default()
    };
    let dest = ConfinedPath::new(tmp.path(), Path::new("demo.kdenlive")).unwrap();
    export_kdenlive_mlt("Demo", &timeline, &[scene(0)], &dest).unwrap();
    let xml = std::fs::read_to_string(dest.as_path()).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let beds = doc
        .descendants()
        .find(|n| n.attribute("id") == Some("playlist_a2"))
        .unwrap();
    let entries: Vec<_> = beds
        .children()
        .filter(|n| n.is_element() && !n.has_tag_name("property"))
        .map(|n| {
            (
                n.tag_name().name(),
                n.attribute("producer"),
                n.attribute("in"),
                n.attribute("out"),
                n.attribute("length"),
            )
        })
        .collect();
    assert_eq!(
        entries,
        [
            ("entry", Some("producer_a0"), Some("0"), Some("29"), None),
            ("blank", None, None, None, Some("60")),
            ("entry", Some("producer_a1"), Some("0"), Some("29"), None),
        ]
    );
    let guides = doc
        .descendants()
        .find(|n| n.attribute("name") == Some("kdenlive:docproperties.guides"))
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(guides.text().unwrap()).unwrap(),
        json!([
            {"comment":"Hook","pos":0,"type":0},{"comment":"Hook","pos":90,"type":1}
        ])
    );
}
