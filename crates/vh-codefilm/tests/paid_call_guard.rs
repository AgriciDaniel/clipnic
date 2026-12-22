//! `generate_veo_official_api` guards itself. The command line checks first, so that a refusal
//! does not use up the approval, but any other caller must be just as safe, and the folder can
//! change between the two checks.
#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use vh_codefilm::flow::{
    FlowShotMode, FlowShotPacket, PaidApiApprovalProof, generate_veo_official_api,
};
use vh_core::ConfinedPath;

fn call(root: &Path, folder: &str, duration_sec: u8) -> String {
    let dest = ConfinedPath::new(&root.join(folder), Path::new("video.mp4")).unwrap();
    let shot = FlowShotPacket {
        shot_id: "shot-01".to_owned(),
        title: String::new(),
        mode: FlowShotMode::TextToVideo,
        prompt: "forest".to_owned(),
        negative_prompt: String::new(),
        aspect_ratio: "16:9".to_owned(),
        duration_sec,
        reference_assets: vec![],
        camera_motion: String::new(),
    };
    let proof = PaidApiApprovalProof {
        approval_id: "offline".to_owned(),
        approved: true,
    };
    let hash = vh_core::ArtifactHash::of_slice(b"");
    generate_veo_official_api(&proof, &shot, root, hash, &dest)
        .unwrap_err()
        .to_string()
}

#[test]
fn the_paid_call_refuses_on_its_own_what_cannot_be_saved() {
    let name = "the_paid_call_refuses_on_its_own_what_cannot_be_saved";
    if let Some(root) = env::var_os("CLIPNIC_PAID_CALL_ROOT").map(PathBuf::from) {
        let started = root.join("started");
        for (folder, duration_sec) in [("taken", 4), ("locked", 4), ("free", 5)] {
            let err = call(&root, folder, duration_sec);
            assert!(!started.exists(), "{folder}: the call started: {err}");
        }
        // The same setup does reach the call when nothing stands in the way.
        let err = call(&root, "free", 4);
        assert!(started.exists(), "{err}");
        return;
    }
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for folder in ["taken", "locked", "free"] {
        fs::create_dir(root.join(folder)).unwrap();
    }
    fs::write(root.join("taken/video.mp4"), "an earlier take").unwrap();
    fs::set_permissions(root.join("locked"), fs::Permissions::from_mode(0o555)).unwrap();
    // The call runs through `sh`, so a fake one shows that it started.
    let bin = root.join("bin");
    fs::create_dir(&bin).unwrap();
    fs::write(bin.join("sh"), "#!/bin/sh\necho x > \"$CLIPNIC_PAID_CALL_ROOT/started\"\nexit 1\n")
        .unwrap();
    fs::set_permissions(bin.join("sh"), fs::Permissions::from_mode(0o755)).unwrap();
    let path = env::join_paths(
        std::iter::once(bin).chain(env::split_paths(&env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let out = Command::new(env::current_exe().unwrap())
        .args(["--exact", name, "--nocapture"])
        .env("CLIPNIC_PAID_CALL_ROOT", root)
        .env("CLIPNIC_TEST_VEO_IN_SERVICE", "1")
        .env("PATH", path)
        .env("GEMINI_API_KEY", "offline-placeholder")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
