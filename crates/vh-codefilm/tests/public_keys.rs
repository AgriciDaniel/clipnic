#![cfg(unix)]
use std::path::{Path, PathBuf};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};
use vh_codefilm::flow::{
    FlowShotPacket, PaidApiApprovalProof, flow_doctor, generate_veo_official_api,
};
use vh_core::{ConfinedPath, api_keys::Provider};

use vh_media::pexels::search_pexels;

fn check_veo(root: &Path) {
    let dest = ConfinedPath::new(root, Path::new("video.mp4")).unwrap();
    let shot = FlowShotPacket {
        shot_id: String::new(),
        title: String::new(),
        mode: vh_codefilm::flow::FlowShotMode::TextToVideo,
        prompt: "forest".to_owned(),
        negative_prompt: String::new(),
        aspect_ratio: "16:9".to_owned(),
        duration_sec: 4,
        reference_assets: vec![],
        camera_motion: String::new(),
    };
    let mut proof = PaidApiApprovalProof {
        approval_id: "offline".to_owned(),
        approved: false,
    };
    let hash = vh_core::ArtifactHash::of_slice(b"");
    assert!(generate_veo_official_api(&proof, &shot, root, hash, &dest).is_err());
    assert!(!root.join("invoked").exists());
    proof.approved = true;
    let err = generate_veo_official_api(&proof, &shot, root, hash, &dest).unwrap_err();
    assert!(!err.to_string().contains("probe-value"));
    assert!(root.join("invoked").exists());
}

#[test]
fn public_keys() {
    if let Ok(case) = std::env::var("CLIPNIC_KEY_TEST_CASE") {
        let root = PathBuf::from(std::env::var_os("HOME").unwrap());
        if matches!(case.as_str(), "saved" | "both") {
            let vault = root.join("vault");
            fs::create_dir(&vault).unwrap();
            for provider in [Provider::Pexels, Provider::Veo] {
                assert!(provider.save("invalid key", &vault).is_err());
                assert!(provider.save("probe-value", &root).is_err());
                provider.save("saved-probe-value", &vault).unwrap();
                let file = root.join("clipnic/keys").join(provider.name());
                assert_eq!(
                    fs::metadata(file).unwrap().permissions().mode() & 0o777,
                    0o600
                );
                assert!(provider.status().starts_with("••••••••"));
                assert!(!provider.status().contains("probe-value"));
            }
        }
        let result = search_pexels("forest", "video", 1);
        if case == "none" || case == "echo" {
            let error = result.unwrap_err().to_string();
            assert!(!error.contains("probe-value"));
            if case == "none" {
                assert!(error.contains("Add your Pexels key"));
            }
        } else {
            assert!(result.is_ok());
            check_veo(&root);
        }
        let report = flow_doctor(Path::new("."));
        assert_eq!(
            report.gemini_api_key_present,
            matches!(case.as_str(), "env" | "alias" | "saved" | "both" | "helper")
        );
        assert!(!format!("{report:?}").contains("probe-value"));
        return;
    }
    let mut failures = Vec::new();
    for case in ["env", "alias", "saved", "both", "none", "echo", "helper"] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let script = if case == "echo" {
            "with-key"
        } else {
            "python3"
        };
        let path = root.join(script);
        fs::write(
            &path,
            r#"#!/bin/sh
if [ "$CLIPNIC_KEY_TEST_CASE" = echo ]; then echo probe-value >&2; exit 1; fi
[ "$PEXELS_API_KEY" = "$EXPECTED" ] || exit 2
echo '[]'
"#,
        )
        .unwrap();
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.env_clear()
            .env("HOME", root)
            .env("PATH", root)
            .env("XDG_CONFIG_HOME", root)
            .env("CLIPNIC_KEY_TEST_CASE", case)
            .env("CLIPNIC_TEST_VEO_IN_SERVICE", "1")
            .env("EXPECTED", "saved-probe-value");
        if matches!(case, "env" | "alias" | "both") {
            cmd.env("PEXELS_API_KEY", "env-probe-value")
                .env("EXPECTED", "env-probe-value")
                .env(
                    if case == "alias" {
                        "GOOGLE_AI_API_KEY"
                    } else {
                        "GEMINI_API_KEY"
                    },
                    "env-probe-value",
                );
        }
        // PATH holds nothing but this folder, and the paid call asks `df` for the free space.
        let df = root.join("df");
        fs::write(&df, "#!/bin/sh\necho Avail\necho 2000000000\n").unwrap();
        fs::set_permissions(df, fs::Permissions::from_mode(0o700)).unwrap();
        let shell = root.join("sh");
        fs::write(
            &shell,
            r#"#!/bin/sh
[ "$GEMINI_API_KEY" = "$EXPECTED" ] || exit 3
[ -z "$GOOGLE_AI_API_KEY$PEXELS_API_KEY" ] || exit 4
case "$*" in *probe-value*) exit 5 ;; esac
echo invoked > "$HOME/invoked"
echo "$GEMINI_API_KEY" >&2
exit 1
"#,
        )
        .unwrap();
        fs::set_permissions(shell, fs::Permissions::from_mode(0o700)).unwrap();
        if matches!(case, "helper" | "both") {
            let helper = root.join("with-key");
            fs::write(
                &helper,
                r#"#!/bin/sh
[ "$CLIPNIC_KEY_TEST_CASE" = helper ] || exit 6
if [ "$1" = --list ]; then echo GOOGLE_AI_API_KEY; exit 0; fi
[ "$1" = -k ] && [ "$3" = -- ] || exit 7
case "$2" in
PEXELS_API_KEY) export PEXELS_API_KEY="$EXPECTED" ;;
GOOGLE_AI_API_KEY) export GEMINI_API_KEY="$EXPECTED" ;;
*) exit 8 ;;
esac
shift 3
exec "$@"
"#,
            )
            .unwrap();
            fs::set_permissions(helper, fs::Permissions::from_mode(0o700)).unwrap();
        }
        let output = cmd.arg("--nocapture").output().unwrap();
        if !output.status.success()
            || [&output.stdout, &output.stderr]
                .iter()
                .any(|stream| String::from_utf8_lossy(stream).contains("probe-value"))
        {
            failures.push(case);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}
