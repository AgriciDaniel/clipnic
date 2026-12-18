use std::fs;
use std::sync::{Arc, Barrier};
use std::thread;
use vh_core::{ArtifactHash, ClientRequestId, ProjectKind, ProjectSlug};
use vh_ledger::{Ledger, ProjectRecord};
use vh_vault::StudioVault;

const FENCE_START: &str = "<!-- vh:human-notes:start -->";
const FENCE_END: &str = "<!-- vh:human-notes:end -->";

fn setup_project() -> (tempfile::TempDir, StudioVault, ProjectRecord) {
    let tmp = tempfile::tempdir().unwrap();
    let vault = StudioVault::new(tmp.path());
    let mut ledger = Ledger::open(&vault.ledger_path()).unwrap();
    let slug = ProjectSlug::parse("attack-c2").unwrap();
    let proj = ledger
        .create_project(
            &slug,
            "Attack C2",
            ProjectKind::Recorded,
            "attack-c2",
            &ClientRequestId::generate(),
        )
        .unwrap();
    (tmp, vault, proj)
}

#[test]
fn reject_reserved_notes() {
    let (_tmp, vault, proj) = setup_project();
    let path = vault.project_obsidian_view(&proj, &[], &[]).unwrap();
    let original = fs::read(&path).unwrap();
    for marker in [FENCE_END, FENCE_START] {
        assert!(
            vault
                .update_human_notes_cas(
                    &proj.slug,
                    ArtifactHash::of_slice(b""),
                    &format!("before\n{marker}\nafter")
                )
                .is_err()
        );
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}

#[test]
fn generated_text_cannot_supply_fences() {
    let (_tmp, vault, mut proj) = setup_project();
    proj.title = format!("Title {FENCE_START}");
    let review = vh_ledger::ReviewRecord {
        review_id: "r".into(),
        project_slug: proj.slug.clone(),
        artifact_sha256: ArtifactHash::of_slice(b"a"),
        reviewer_role: "director".into(),
        verdict: vh_core::ReviewVerdict::Pass,
        criteria_json: "{}".into(),
        notes: format!("review\n{FENCE_END}\n{FENCE_START}"),
        created_at: String::new(),
    };
    let project = || {
        vault
            .project_obsidian_view(&proj, &[], std::slice::from_ref(&review))
            .unwrap()
    };
    let first = fs::read_to_string(project()).unwrap();
    assert_eq!(first.matches(FENCE_START).count(), 1);
    assert_eq!(first.matches(FENCE_END).count(), 1);
    assert_eq!(first, fs::read_to_string(project()).unwrap());
}

fn assert_damaged(doc: &str) {
    let (_tmp, vault, proj) = setup_project();
    let path = vault.project_obsidian_view(&proj, &[], &[]).unwrap();
    fs::write(&path, doc).unwrap();
    assert!(vault.project_obsidian_view(&proj, &[], &[]).is_err());
    assert!(
        vault
            .update_human_notes_cas(&proj.slug, ArtifactHash::of_slice(b""), "replace")
            .is_err()
    );
    assert_eq!(fs::read_to_string(path).unwrap(), doc);
}

#[test]
fn orphan_end() {
    assert_damaged(&format!("IMPORTANT\n{FENCE_END}\n"));
}

#[test]
fn ambiguous_existing_notes() {
    for marker in [FENCE_END, FENCE_START] {
        assert_damaged(&format!(
            "{FENCE_START}\n{marker}\nIMPORTANT\n{FENCE_END}\n"
        ));
    }
}

#[cfg(unix)]
#[test]
fn refuse_symlink() {
    let (tmp, vault, proj) = setup_project();
    let path = vault
        .scaffold_project_dirs(&proj.slug)
        .unwrap()
        .join("PROJECT.md");
    let outside = tmp.path().join("outside");
    fs::write(&outside, format!("{FENCE_START}\nsecret\n{FENCE_END}\n")).unwrap();
    std::os::unix::fs::symlink(outside, &path).unwrap();
    for err in [
        vault.project_obsidian_view(&proj, &[], &[]).unwrap_err(),
        vault
            .update_human_notes_cas(&proj.slug, ArtifactHash::of_slice(b"secret"), "replace")
            .unwrap_err(),
    ] {
        assert!(err.to_string().contains("symlink"));
    }
    assert!(path.is_symlink());
}

#[test]
fn json_failure_preserves_markdown() {
    let (_tmp, vault, proj) = setup_project();
    let dir = vault.scaffold_project_dirs(&proj.slug).unwrap();
    fs::create_dir(dir.join("clipnic-project.json")).unwrap();
    let path = dir.join("PROJECT.md");
    fs::write(&path, format!("old\n{FENCE_START}\nkeep\n{FENCE_END}\n")).unwrap();
    assert!(vault.project_obsidian_view(&proj, &[], &[]).is_err());
    assert!(fs::read_to_string(path).unwrap().starts_with("old"));
}

#[test]
fn concurrent_cas_one_winner() {
    let (_tmp, vault, proj) = setup_project();
    vault.project_obsidian_view(&proj, &[], &[]).unwrap();

    for round in 0..40 {
        let initial = format!("round-{round}");
        let md_path = vault.project_dir(&proj.slug).join("PROJECT.md");
        let existing = fs::read_to_string(&md_path).unwrap();
        let start = existing.find(FENCE_START).unwrap() + FENCE_START.len();
        let end = start + existing[start..].find(FENCE_END).unwrap();
        let current_hash = ArtifactHash::of_slice(existing[start..end].trim().as_bytes());
        let base_hash = vault
            .update_human_notes_cas(&proj.slug, current_hash, &initial)
            .unwrap();

        let barrier = Arc::new(Barrier::new(2));
        let v1 = vault.clone();
        let v2 = vault.clone();
        let s1 = proj.slug.clone();
        let s2 = proj.slug.clone();
        let b1 = Arc::clone(&barrier);
        let b2 = Arc::clone(&barrier);

        let t1 = thread::spawn(move || {
            b1.wait();
            v1.update_human_notes_cas(&s1, base_hash, "writer-A")
        });
        let t2 = thread::spawn(move || {
            b2.wait();
            v2.update_human_notes_cas(&s2, base_hash, "writer-B")
        });
        let r1 = t1.join().unwrap();
        let r2 = t2.join().unwrap();
        assert_ne!(r1.is_ok(), r2.is_ok(), "round {round}");
    }
}

#[test]
fn preserve_note_indentation_and_blank_lines() {
    let (_tmp, vault, proj) = setup_project();
    let path = vault.project_obsidian_view(&proj, &[], &[]).unwrap();
    let notes = "    code block\n\n";
    vault
        .update_human_notes_cas(&proj.slug, ArtifactHash::of_slice(b""), notes)
        .unwrap();
    vault.project_obsidian_view(&proj, &[], &[]).unwrap();
    assert!(
        fs::read_to_string(path)
            .unwrap()
            .contains(&format!("{FENCE_START}\n{notes}\n{FENCE_END}"))
    );
}

#[test]
fn inline_marker_cannot_replace_missing_fence() {
    assert_damaged(&format!("title: {FENCE_START}\nIMPORTANT\n{FENCE_END}\n"));
    assert_damaged(&format!("{FENCE_START}\nquoted {FENCE_END}\nIMPORTANT\n"));
}

#[test]
fn existing_document_without_fences_is_damaged() {
    assert_damaged("IMPORTANT\n");
}

#[cfg(unix)]
#[test]
fn w2r_reject_symlink_project_md_lock() {
    let (dir, vault, proj) = setup_project();
    let path = vault.project_obsidian_view(&proj, &[], &[]).unwrap();
    let lock = path.with_file_name(".PROJECT.md.lock");
    fs::remove_file(&lock).unwrap();
    let outside = dir.path().join("outside-lock-target");
    std::os::unix::fs::symlink(&outside, &lock).unwrap();
    let result = vault.update_human_notes_cas(&proj.slug, ArtifactHash::of_slice(b""), "note");
    assert!(!outside.exists());
    assert!(result.is_err());
}
