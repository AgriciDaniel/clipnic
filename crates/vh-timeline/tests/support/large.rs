//! Shared disk fixture for timeline consumers.
use vh_timeline::{ProjectTimeline, TimelineHistory, VideoTrackClip};

pub fn seed(root: &std::path::Path) {
    let mut timeline = ProjectTimeline {
        title: "Large timeline".into(),
        ..ProjectTimeline::default()
    };
    for i in 0..300 {
        timeline.video_clips.push(VideoTrackClip::new(
            format!("{i}.mp4").into(),
            "clip".into(),
            1000,
        ));
    }
    let mut history = TimelineHistory::new(timeline);
    for i in 0..50 {
        history.commit_timeline(
            "test",
            &format!("Edit {i}"),
            history.current.timeline.clone(),
        );
    }
    history.save_atomic(root).expect("save large timeline");
    let path = TimelineHistory::timeline_file(root);
    assert!(path.metadata().expect("metadata").len() < 512 * 1024);
}
