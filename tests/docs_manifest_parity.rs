use serde::Deserialize;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
struct DocsManifest {
    docs_root: String,
    sections: Vec<DocsSection>,
}

#[derive(Debug, Deserialize)]
struct DocsSection {
    title: String,
    pages: Vec<DocsPage>,
}

#[derive(Debug, Deserialize)]
struct DocsPage {
    slug: String,
    title: String,
    file: String,
}

fn repo_root() -> PathBuf {
    if let Ok(dir) = std::env::var("CARGO_MANIFEST_DIR") {
        let candidate = PathBuf::from(dir);
        if candidate.join("docs/docs.json").is_file() {
            return candidate;
        }
    }
    PathBuf::from(".")
}

fn collect_markdown_files(root: &Path, dir: &Path, out: &mut BTreeSet<String>) {
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("failed to read docs directory {}: {e}", dir.display()));
    for entry in entries {
        let entry = entry.expect("read_dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_markdown_files(root, &path, out);
        } else if path.extension().and_then(|s| s.to_str()) == Some("md") {
            let rel = path
                .strip_prefix(root)
                .expect("strip_prefix")
                .to_string_lossy()
                .replace('\\', "/");
            if rel != "SUMMARY.md" {
                out.insert(rel);
            }
        }
    }
}

fn parse_summary_files(summary: &str) -> Vec<String> {
    let mut files = Vec::new();
    for line in summary.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('-') {
            continue;
        }
        let Some(open) = trimmed.find("](") else {
            continue;
        };
        let rest = &trimmed[open + 2..];
        let Some(close) = rest.find(')') else {
            continue;
        };
        let target = rest[..close].trim();
        if target.is_empty() {
            continue;
        }
        files.push(target.to_string());
    }
    files
}

#[test]
fn docs_manifest_summary_and_book_files_have_exact_parity() {
    let root = repo_root();
    let manifest_path = root.join("docs/docs.json");
    let manifest_raw = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", manifest_path.display()));
    let manifest: DocsManifest = serde_json::from_str(&manifest_raw)
        .unwrap_or_else(|e| panic!("failed to parse {}: {e}", manifest_path.display()));

    let docs_root = root.join(&manifest.docs_root);
    assert!(
        docs_root.is_dir(),
        "docs_root '{}' does not exist",
        docs_root.display()
    );

    // 1. Collect files and validate uniqueness/non-emptiness in docs/docs.json.
    let mut manifest_files = BTreeSet::new();
    let mut manifest_slugs = BTreeSet::new();
    for section in &manifest.sections {
        assert!(
            !section.title.trim().is_empty(),
            "docs/docs.json contains a section with an empty title"
        );
        for page in &section.pages {
            assert!(
                !page.title.trim().is_empty(),
                "docs/docs.json page '{}' has an empty title",
                page.file
            );
            assert!(
                manifest_slugs.insert(page.slug.clone()),
                "duplicate slug '{}' in docs/docs.json",
                page.slug
            );
            assert!(
                manifest_files.insert(page.file.clone()),
                "duplicate file '{}' in docs/docs.json",
                page.file
            );
            let full_path = docs_root.join(&page.file);
            assert!(
                full_path.is_file(),
                "docs/docs.json references missing file '{}'",
                page.file
            );
        }
    }

    // 2. Collect files referenced in docs/book/src/SUMMARY.md.
    let summary_path = docs_root.join("SUMMARY.md");
    let summary_raw = fs::read_to_string(&summary_path)
        .unwrap_or_else(|e| panic!("failed to read {}: {e}", summary_path.display()));
    let summary_list = parse_summary_files(&summary_raw);
    let mut summary_files = BTreeSet::new();
    for file in summary_list {
        assert!(
            summary_files.insert(file.clone()),
            "duplicate chapter '{}' in SUMMARY.md",
            file
        );
        let full_path = docs_root.join(&file);
        assert!(
            full_path.is_file(),
            "SUMMARY.md references missing file '{}'",
            file
        );
    }

    // 3. Collect all markdown files under docs/book/src (excluding SUMMARY.md).
    let mut disk_files = BTreeSet::new();
    collect_markdown_files(&docs_root, &docs_root, &mut disk_files);

    assert_eq!(
        manifest_files, summary_files,
        "docs/docs.json and docs/book/src/SUMMARY.md must reference the exact same chapter set"
    );
    assert_eq!(
        manifest_files, disk_files,
        "docs/docs.json must have 1:1 parity with docs/book/src/**/*.md (excluding SUMMARY.md)"
    );
    assert_eq!(
        summary_files, disk_files,
        "docs/book/src/SUMMARY.md must have 1:1 parity with docs/book/src/**/*.md (excluding SUMMARY.md)"
    );
}
