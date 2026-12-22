//! Which source files may start programs or use the network.
//!
//! A new entry is a decision, not a formality: check that the program name is fixed, that no
//! outside text becomes an option, and that the child has a time limit. Test code is not counted.

use std::collections::BTreeSet;
use std::path::Path;

const MAY_START_PROGRAMS: &[&str] = &[
    "vh-app/src/clipboard.rs",
    "vh-app/src/jobs.rs",
    "vh-app/src/playback.rs",
    "vh-app/src/social_preview.rs",
    "vh-app/src/state.rs",
    "vh-app/src/views/films.rs",
    "vh-app/src/views/primitives.rs",
    "vh-cli/src/commands_produce.rs",
    "vh-cli/src/commands_sculta.rs",
    "vh-cli/src/commands_studio.rs",
    "vh-codefilm/src/contact_sheet.rs",
    "vh-codefilm/src/fframes.rs",
    "vh-codefilm/src/flow.rs",
    "vh-codefilm/src/forensics.rs",
    "vh-codefilm/src/remotion_21st.rs",
    "vh-codefilm/src/sandbox.rs",
    "vh-core/src/proc.rs",
    "vh-edl/src/lib.rs",
    "vh-edl/src/probe.rs",
    "vh-herdr/src/lib.rs",
    "vh-media/src/anti_slideshow.rs",
    "vh-media/src/earshot.rs",
    "vh-media/src/lib.rs",
    "vh-media/src/open_archive.rs",
    "vh-media/src/pexels.rs",
    "vh-media/src/qc.rs",
    "vh-media/src/stream_player.rs",
    "vh-polish/src/lib.rs",
    "vh-produce/src/lib.rs",
    "vh-produce/src/verify.rs",
    "vh-runtime/src/engine.rs",
    "vh-runtime/src/engine/steer.rs",
    "vh-runtime/src/laya.rs",
    "vh-runtime/src/models.rs",
    "vh-score/src/lib.rs",
    "vh-transcript/src/engine.rs",
];

/// Files that open sockets, look up names, or start `curl` or `npx`. Other programs that go
/// online by themselves, such as the installers of optional engines, are not noticed.
const MAY_USE_NETWORK: &[&str] = &[
    // The local socket between the app and its agents, and the HTTP transport.
    "vh-mcp/src/lib.rs",
    "vh-mcp/src/mcp2/tools.rs",
    "vh-mcp/src/mcp2/transport.rs",
    // The paid Veo call.
    "vh-codefilm/src/flow.rs",
    // Searches and adds 21st.dev components.
    "vh-codefilm/src/remotion_21st.rs",
    // Refuses private addresses before a page is captured.
    "vh-codefilm/src/huashu_design.rs",
    // Downloads the pinned Sculta release.
    "vh-cli/src/commands_sculta.rs",
    // Downloads from fixed hosts.
    "vh-media/src/open_archive.rs",
    "vh-media/src/pexels.rs",
];

/// Whole files that exist only for tests.
fn is_test_file(path: &str) -> bool {
    path.contains("attack")
        || path.contains("tests")
        || path.ends_with("fixtures.rs")
        || path.ends_with("parent_death.rs")
        || path.ends_with("studio_walk.rs")
}

/// Source without comments and without items marked `#[test]` or `#[cfg(test)]`. Relies on the
/// closing brace standing at the indentation of the attribute, as rustfmt writes it.
fn shipped_code(source: &str) -> String {
    let mut kept = String::new();
    let mut skipping: Option<usize> = None;
    for line in source.lines() {
        let text = line.trim_start();
        let indent = line.len() - text.len();
        if let Some(at) = skipping {
            let ended = matches!(text.trim_end(), "}" | "};") || {
                text.trim_end().ends_with(';') && !text.starts_with("//")
            };
            if indent == at && ended {
                skipping = None;
            }
        } else if ["#[test]", "#[gpui::test]", "#[cfg(test)]", "#[cfg(all(test"]
            .iter()
            .any(|attr| text.starts_with(attr))
        {
            skipping = Some(indent);
        } else if !text.starts_with("//") {
            kept.push_str(line);
            kept.push('\n');
        }
    }
    kept
}

fn sources(dir: &Path, found: &mut Vec<std::path::PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

fn files_containing(needles: &[&str]) -> BTreeSet<String> {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let mut found = Vec::new();
    for entry in std::fs::read_dir(crates).unwrap() {
        let src = entry.unwrap().path().join("src");
        if src.is_dir() {
            sources(&src, &mut found);
        }
    }
    assert!(found.len() > 100, "the source tree was not found");
    found
        .into_iter()
        .filter_map(|path| {
            let name = path
                .strip_prefix(crates)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            let code = shipped_code(&std::fs::read_to_string(&path).unwrap());
            (!is_test_file(&name) && needles.iter().any(|n| code.contains(n))).then_some(name)
        })
        .collect()
}

fn assert_limited(what: &str, needles: &[&str], allowed: &[&str]) {
    let found = files_containing(needles);
    let allowed: BTreeSet<String> = allowed.iter().map(|s| (*s).to_owned()).collect();
    let new: Vec<_> = found.difference(&allowed).collect();
    let stale: Vec<_> = allowed.difference(&found).collect();
    assert!(new.is_empty(), "new files that {what}: {new:?}");
    assert!(stale.is_empty(), "listed files that no longer {what}: {stale:?}");
}

#[test]
fn only_listed_files_start_programs() {
    assert_limited(
        "start programs",
        &["Command::new(", "Command as "],
        MAY_START_PROGRAMS,
    );
}

#[test]
fn only_listed_files_use_the_network() {
    assert_limited(
        "use the network",
        &[
            "TcpListener::",
            "TcpStream::",
            "UdpSocket::",
            "UnixListener::",
            "UnixStream::",
            "ToSocketAddrs",
            "\"curl\"",
            "exec curl",
            "\"npx\"",
        ],
        MAY_USE_NETWORK,
    );
}
