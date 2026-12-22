//! While Google's video model is shut down, no page may send a person or an agent to the paid call.

use std::path::{Path, PathBuf};

use vh_core::paid_video::VEO_SHUT_DOWN;

fn pages(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap();
        // Sources as they were captured, and what a running app writes.
        if path.is_dir() && ![".raw", "_system", "Projects", "Conversations"].contains(&name) {
            pages(&path, found);
        } else if path.extension().is_some_and(|e| e == "md") {
            found.push(path);
        }
    }
}

/// Finds a paid offer that names Veo without saying that it is off. An offer in other words is
/// left to the reader.
#[test]
fn no_page_offers_paid_veo_video() {
    let Some(date) = VEO_SHUT_DOWN else {
        return;
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = vec![
        root.join("README.md"),
        root.join("THIRD_PARTY_NOTICES.md"),
        root.join("docs/INSTALL.md"),
        root.join("docs/HOW-IT-WORKS.md"),
    ];
    pages(&root.join("studio-vault"), &mut found);
    let (mut offers, mut says_so) = (Vec::new(), 0);
    for page in found {
        let text = std::fs::read_to_string(&page).unwrap();
        for (at, line) in text.lines().enumerate().filter(|(_, l)| l.contains("Veo")) {
            let line_lower = line.to_lowercase();
            if line.contains("switched off") {
                says_so += usize::from(line.contains(date));
            } else if ["paid", "approv", "gated", "spend"].iter().any(|w| line_lower.contains(w)) {
                offers.push(format!("{}:{}", page.display(), at + 1));
            }
        }
    }
    assert!(offers.is_empty(), "these lines offer paid Veo video: {offers:#?}");
    assert!(says_so >= 10, "the pages were not read, or name another date: {says_so}");
}
