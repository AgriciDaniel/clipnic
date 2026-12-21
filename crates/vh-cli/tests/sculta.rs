use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

fn run(root: &Path, args: &[&str], input: &str, code: i32) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .current_dir(root)
        .args(["--json", "--vault", ".", "sculta"])
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert_eq!(result.status.code(), Some(code), "{args:?}: {result:?}");
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn sculta_install_plan_is_offline() {
    let tmp = tempfile::tempdir().unwrap();
    let expected = vh_codefilm::ScultaAdapter::release_asset_for_current_platform(
        vh_codefilm::sculta::SCULTA_PINNED_VERSION,
    )
    .unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .current_dir(tmp.path())
        .env("PATH", "")
        .env("CLIPNIC_DATA_DIR", tmp.path())
        .args([
            "sculta",
            "install",
            "--version",
            "v0.4.7",
            "--dry-run",
            "--json",
        ])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let plan: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        plan["install_dir"],
        tmp.path().join("engines/sculta/bin").to_str().unwrap()
    );
    assert_eq!(plan["download_url"], expected.download_url);
    assert_eq!(plan["sha256_url"], expected.sha256_url);
    assert_eq!(plan["pinned_sha256"], expected.pinned_sha256.unwrap());
    assert!(!tmp.path().join("engines").exists());

    // Human-readable dry-run output without --json.
    let human = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .current_dir(tmp.path())
        .env("PATH", "")
        .env("CLIPNIC_DATA_DIR", tmp.path())
        .args(["sculta", "install", "--version", "v0.4.7", "--dry-run"])
        .output()
        .unwrap();
    assert!(human.status.success(), "{human:?}");
    let human_stdout = String::from_utf8_lossy(&human.stdout);
    assert!(
        human_stdout.contains("Sculta install dry-run"),
        "{human_stdout}"
    );
    assert!(human_stdout.contains(expected.archive_name), "{human_stdout}");

    // Top-level `clipnic doctor` exposes the `pillars.sculta` readiness report.
    let doc = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .current_dir(tmp.path())
        .args(["--vault", ".", "doctor"])
        .output()
        .unwrap();
    assert!(doc.status.success(), "{doc:?}");
    let doc_json: Value = serde_json::from_slice(&doc.stdout).unwrap();
    assert_eq!(
        doc_json["pillars"]["sculta"]["pinned_version"],
        vh_codefilm::sculta::SCULTA_PINNED_VERSION
    );
}

#[test]
fn sculta_cli_round_trip_when_installed() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let doctor = run(root, &["doctor"], "", 0);
    assert_eq!(doctor["pinned_version"], "v0.4.7");
    let eval = ["eval", "-", "--project", ".", "--name", "part"];
    assert_eq!(run(root, &eval, "load(\"part.blend\")", 2)["ok"], false);
    if !vh_codefilm::sculta::ScultaAdapter::default().doctor().ready {
        return;
    }
    assert_eq!(doctor["ready"], true);
    assert!(
        run(root, &["spec"], "", 0)["spec"]
            .as_str()
            .unwrap()
            .contains("box(")
    );
    let script = "box(4,2,0.4) | cut(cyl(0.5,1))";
    std::fs::write(root.join("part.sculta"), script).unwrap();
    std::fs::create_dir_all(root.join("Projects/Active/demo")).unwrap();
    assert_eq!(
        run(
            root,
            &[
                "lint",
                "part.sculta",
                "--project",
                "demo",
                "--profile",
                "general"
            ],
            "",
            0
        )["clean"],
        true
    );
    let built = run(root, &eval, script, 0);
    for key in ["mesh_path", "preview_png_path"] {
        assert!(Path::new(built[key].as_str().unwrap()).is_file());
    }
    assert_eq!(
        run(
            root,
            &["inspect", "work/3d/part/scene.glb", "--project", "."],
            "",
            0
        )["watertight"],
        true
    );
    let vid = run(
        root,
        &[
            "render-video",
            "-",
            "--project",
            ".",
            "--name",
            "spin-cli",
            "--motion",
            "hero_arc",
            "--duration",
            "0.5",
            "--fps",
            "12",
            "--width",
            "320",
            "--height",
            "256",
        ],
        "p = box(2, 1, 0.5) | rot(0, 0, 90 * t)",
        0,
    );
    assert_eq!(vid["ok"], true);
    assert_eq!(vid["frame_count"], 6);
    for key in ["video_path", "mesh_path", "preview_png_path"] {
        assert!(Path::new(vid[key].as_str().unwrap()).is_file());
    }
    std::fs::write(
        root.join("open.obj"),
        "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n",
    )
    .unwrap();
    let mut imports = eval.to_vec();
    imports.push("--allow-project-imports");
    assert_eq!(
        run(root, &imports, "load(\"open.obj\")", 3)["strict_failed"],
        true
    );
}

#[test]
fn sculta_public_tools_pass_static_audit() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("tools.json");
    let defs = vh_mcp::mcp2::tools::public_tool_definitions();
    std::fs::write(&path, serde_json::to_vec_pretty(&defs).unwrap()).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_clipnic"))
        .current_dir(tmp.path())
        .args(["audit-mcp", "--json", "--fail-on-high", "--target"])
        .arg(path)
        .output()
        .unwrap();
    let report: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "{report}");
    assert_eq!(report["files_scanned"], 1);
    assert_eq!(report["total_findings"], 0, "{report}");
    assert_eq!(report["truncated"], false);
}
