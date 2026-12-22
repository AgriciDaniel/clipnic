//! `docs/TRUST.md` may only make claims that point at code or tests that exist.

use std::path::Path;

#[test]
fn every_claim_points_at_something_that_exists() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let page = std::fs::read_to_string(root.join("docs/TRUST.md")).unwrap();
    let mut claims = 0;
    for line in page.lines().filter(|l| l.starts_with("- ")) {
        claims += 1;
        // Text between backticks sits at the odd positions.
        let pointers: Vec<&str> = line
            .split('`')
            .skip(1)
            .step_by(2)
            .filter(|p| p.starts_with("crates/"))
            .collect();
        assert!(!pointers.is_empty(), "no code or test named: {line}");
        for pointer in pointers {
            let (file, name) = pointer.split_once("::").unwrap_or((pointer, ""));
            let source = std::fs::read_to_string(root.join(file))
                .unwrap_or_else(|e| panic!("{file}: {e}"));
            assert!(
                name.is_empty() || source.contains(&format!("fn {name}(")),
                "{file} has no function {name}"
            );
        }
    }
    assert!(claims >= 15, "the page was not read");
}
