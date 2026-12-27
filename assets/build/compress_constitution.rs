use flate2::{Compression, write::GzEncoder};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use std::env;
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;

mod constitution_admission;

// Every map here is a BTreeMap, not a HashMap. serde writes these maps into the
// JSON that the binary embeds, and HashMap iteration order changes from build to
// build, so identical inputs would give different binaries (#1176).
#[derive(Debug, Serialize, Deserialize, Clone)]
struct ConstitutionGraph {
    nodes: BTreeMap<String, ConstitutionNode>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
struct ConstitutionNode {
    title: String,
    category: String,
    #[serde(default)]
    authority: String,
    #[serde(default)]
    binding: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    terms: Vec<String>,
    #[serde(default)]
    links: ConstitutionLinks,
    #[serde(default)]
    sections: BTreeMap<String, Vec<String>>,
    #[serde(flatten)]
    extra: BTreeMap<String, Value>,
}

#[derive(Debug, Serialize, Deserialize, Clone, Default)]
struct ConstitutionLinks {
    #[serde(default)]
    references: Vec<String>,
    #[serde(default)]
    referenced_by: Vec<String>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    println!("cargo:rerun-if-changed=assets/kernel_orientation.json");
    println!("cargo:rerun-if-changed=assets/constitution_directive_ids.json");
    println!("cargo:rerun-if-changed=CHANGELOG.md");
    println!("cargo:rerun-if-changed=docs/agent/");
    println!("cargo:rerun-if-changed=assets/build/compress_constitution.rs");
    println!("cargo:rerun-if-changed=assets/build/constitution_admission.rs");

    let manifest_dir = env::var("CARGO_MANIFEST_DIR")?;
    let out_dir = env::var("OUT_DIR")?;
    let manifest_root = Path::new(&manifest_dir);
    let include_bundled_constitution = env::var_os("CARGO_FEATURE_BUNDLED_CONSTITUTION").is_some();

    let mut graph = ConstitutionGraph {
        nodes: BTreeMap::new(),
    };
    let mut bundled_constitution_node_count = 0usize;

    // 1. Always embed the tiny Kernel Minimum Orientation (`core/KERNEL_ORIENTATION`, ~3 KB).
    let kernel_orientation_path = manifest_root.join("assets/kernel_orientation.json");
    assert!(
        kernel_orientation_path.exists(),
        "assets/kernel_orientation.json not found at {}",
        kernel_orientation_path.display()
    );
    let kernel_orientation_raw = fs::read_to_string(&kernel_orientation_path)?;
    let kernel_orientation_node: ConstitutionNode = serde_json::from_str(&kernel_orientation_raw)?;
    graph.nodes.insert(
        "core/KERNEL_ORIENTATION".to_string(),
        kernel_orientation_node,
    );

    // 2. Optionally embed the full legacy `assets/constitution.json` corpus ONLY when
    //    `--features bundled-constitution` is explicitly enabled (#2767).
    if include_bundled_constitution {
        println!("cargo:rerun-if-changed=assets/constitution.json");
        let json_path = manifest_root.join("assets/constitution.json");
        assert!(
            json_path.exists(),
            "assets/constitution.json not found at {}",
            json_path.display()
        );
        let json_content = fs::read_to_string(&json_path)?;
        constitution_admission::validate(&serde_json::from_str(&json_content)?)?;
        let bundled: ConstitutionGraph = serde_json::from_str(&json_content)?;
        bundled_constitution_node_count = bundled.nodes.len();
        for (id, node) in bundled.nodes {
            graph.nodes.insert(id, node);
        }
    }

    // 3. Always ingest working agent API documentation from `docs/agent/*.md`.
    let docs_root = manifest_root.join("docs");
    let agent_docs_dir = docs_root.join("agent");
    if agent_docs_dir.exists() {
        ingest_docs_recursive(&docs_root, &agent_docs_dir, &mut graph)?;
    }

    // 4. Load the compact stable historical directive ID registry (~6 KB, zero doctrine prose)
    //    so existing `.decapod/OVERRIDE.md` files validate cleanly without embedding doctrine text.
    let directive_ids_path = manifest_root.join("assets/constitution_directive_ids.json");
    let historical_directive_ids: Vec<String> = if directive_ids_path.exists() {
        let raw = fs::read_to_string(&directive_ids_path)?;
        serde_json::from_str(&raw)?
    } else {
        Vec::new()
    };

    // 5. Always embed bounded recent `CHANGELOG.md` slice for `decapod docs changelog`.
    let changelog_slice = read_recent_changelog_slice(&manifest_root.join("CHANGELOG.md"), 25);

    generate_rust_module(
        &graph,
        &changelog_slice,
        &historical_directive_ids,
        include_bundled_constitution,
        bundled_constitution_node_count,
        Path::new(&out_dir),
    )?;

    Ok(())
}

/// Extract a bounded, deterministic slice containing the header and up to `max_releases`
/// most recent `## [...]` Keep-a-Changelog release sections for embedding into the binary.
fn read_recent_changelog_slice(path: &Path, max_releases: usize) -> String {
    let Ok(raw) = fs::read_to_string(path) else {
        return String::new();
    };
    let mut out = String::new();
    let mut release_count = 0usize;
    for line in raw.lines() {
        if line.starts_with("## [") && !line.starts_with("## [Unreleased]") {
            if release_count >= max_releases {
                break;
            }
            release_count += 1;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

fn ingest_docs_recursive(
    base_dir: &Path,
    current_dir: &Path,
    graph: &mut ConstitutionGraph,
) -> Result<(), Box<dyn std::error::Error>> {
    for entry in fs::read_dir(current_dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            ingest_docs_recursive(base_dir, &path, graph)?;
        } else if path.extension().is_some_and(|ext| ext == "md") {
            let rel_path = path.strip_prefix(base_dir)?;
            let id = format!("docs/{}", rel_path.to_string_lossy().replace('\\', "/"));
            let content = fs::read_to_string(&path)?;

            graph.nodes.insert(
                id,
                ConstitutionNode {
                    title: rel_path.file_name().unwrap().to_string_lossy().to_string(),
                    category: "docs".to_string(),
                    authority: "doctrine".to_string(),
                    binding: "advisory".to_string(),
                    links: ConstitutionLinks::default(),
                    summary: String::new(),
                    terms: vec![],
                    sections: {
                        let mut map = BTreeMap::new();
                        map.insert("concepts".to_string(), vec![content]);
                        map
                    },
                    extra: BTreeMap::new(),
                },
            );
        }
    }
    Ok(())
}

fn gzip_compress(data: &[u8]) -> Vec<u8> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).unwrap();
    encoder.finish().unwrap()
}

fn generate_rust_module(
    graph: &ConstitutionGraph,
    changelog_slice: &str,
    historical_directive_ids: &[String],
    include_bundled_constitution: bool,
    bundled_constitution_node_count: usize,
    out_dir: &Path,
) -> Result<(), Box<dyn std::error::Error>> {
    let out_path = out_dir.join("constitution_compressed.rs");
    let mut file = File::create(&out_path)?;

    writeln!(
        file,
        "// Auto-generated by assets/build/compress_constitution.rs"
    )?;
    writeln!(file, "// Do not edit manually")?;
    writeln!(file)?;
    writeln!(file, "use flate2::read::GzDecoder;")?;
    writeln!(file, "use std::io::Read;")?;
    writeln!(file)?;
    writeln!(
        file,
        "/// Whether the full legacy `assets/constitution.json` corpus was embedded at compile time."
    )?;
    writeln!(
        file,
        "pub const BUNDLED_CONSTITUTION_INCLUDED: bool = {include_bundled_constitution};"
    )?;
    writeln!(
        file,
        "/// Number of doctrine nodes embedded from `assets/constitution.json` (0 in default slim kernel)."
    )?;
    writeln!(
        file,
        "pub const BUNDLED_CONSTITUTION_NODE_COUNT: usize = {bundled_constitution_node_count};"
    )?;
    writeln!(file)?;
    writeln!(
        file,
        "/// Decompress gzipped embedded orientation/docs record"
    )?;
    writeln!(
        file,
        "pub fn decompress(bytes: &[u8]) -> Result<String, std::io::Error> {{"
    )?;
    writeln!(file, "    let mut decoder = GzDecoder::new(bytes);")?;
    writeln!(file, "    let mut s = String::new();")?;
    writeln!(file, "    decoder.read_to_string(&mut s)?;")?;
    writeln!(file, "    Ok(s)")?;
    writeln!(file, "}}")?;
    writeln!(file)?;

    // Sort IDs for deterministic output
    let mut ids: Vec<_> = graph.nodes.keys().collect();
    ids.sort();

    // Generate byte slices for each compressed node content
    for id in &ids {
        let node = &graph.nodes[*id];
        let struct_name = id_to_const_name(id);
        let content = serde_json::to_string(&node)?;
        let compressed = gzip_compress(content.as_bytes());

        writeln!(file, "/// Compressed content for: {id}")?;
        writeln!(file, "pub const {struct_name}_GZ: &[u8] = &{compressed:?};")?;
    }

    writeln!(file)?;
    writeln!(file, "/// Get decompressed embedded document by ID")?;
    writeln!(
        file,
        "pub fn get_decompressed(id: &str) -> Option<String> {{"
    )?;
    writeln!(file, "    match id {{")?;

    for id in &ids {
        let struct_name = id_to_const_name(id);
        writeln!(file, "        \"{id}\" => {{")?;
        writeln!(
            file,
            "            let mut decoder = GzDecoder::new({struct_name}_GZ);"
        )?;
        writeln!(file, "            let mut s = String::new();")?;
        writeln!(file, "            decoder.read_to_string(&mut s).ok()?;")?;
        writeln!(file, "            Some(s)")?;
        writeln!(file, "        }}")?;
    }

    writeln!(file, "        _ => None,")?;
    writeln!(file, "    }}")?;
    writeln!(file, "}}")?;

    // Generate list function
    writeln!(file)?;
    writeln!(file, "/// List all embedded document IDs")?;
    writeln!(file, "pub fn list_ids() -> Vec<&'static str> {{")?;
    writeln!(file, "    vec![")?;
    for id in &ids {
        writeln!(file, "        \"{id}\",")?;
    }
    writeln!(file, "    ]")?;
    writeln!(file, "}}")?;

    // Generate graph metadata function
    writeln!(file)?;
    writeln!(
        file,
        "/// Get node metadata (category, title, dependencies)"
    )?;
    writeln!(
        file,
        "pub fn get_metadata(id: &str) -> Option<(&'static str, &'static str, Vec<&'static str>)> {{"
    )?;
    writeln!(file, "    match id {{")?;
    for id in &ids {
        let node = &graph.nodes[*id];
        let deps: Vec<String> = node
            .links
            .references
            .iter()
            .map(|s| format!("\"{s}\""))
            .collect();
        writeln!(
            file,
            "        \"{id}\" => Some((\"{}\", \"{}\", vec![{}])),",
            node.category,
            node.title,
            deps.join(", ")
        )?;
    }
    writeln!(file, "        _ => None,")?;
    writeln!(file, "    }}")?;
    writeln!(file, "}}")?;

    // Emit compact historical directive ID list (IDs only, zero doctrine prose) for OVERRIDE.md compatibility.
    writeln!(file)?;
    writeln!(
        file,
        "/// Stable historical Constitution directive IDs (IDs only, zero doctrine prose) for `.decapod/OVERRIDE.md` compatibility."
    )?;
    writeln!(
        file,
        "pub const HISTORICAL_CONSTITUTION_DIRECTIVE_IDS: &[&str] = &["
    )?;
    for id in historical_directive_ids {
        writeln!(file, "    \"{id}\",")?;
    }
    writeln!(file, "];")?;

    // Embed bounded recent changelog slice for `decapod docs changelog` (`changelog_reader`).
    let compressed_changelog = gzip_compress(changelog_slice.as_bytes());
    writeln!(file)?;
    writeln!(
        file,
        "/// Gzipped recent releases from CHANGELOG.md embedded at compile time."
    )?;
    writeln!(
        file,
        "pub const EMBEDDED_CHANGELOG_GZ: &[u8] = &{compressed_changelog:?};"
    )?;
    writeln!(file)?;
    writeln!(file, "/// Decompress embedded recent CHANGELOG.md entries.")?;
    writeln!(
        file,
        "pub fn get_embedded_changelog_raw() -> Option<String> {{"
    )?;
    writeln!(
        file,
        "    let mut decoder = GzDecoder::new(EMBEDDED_CHANGELOG_GZ);"
    )?;
    writeln!(file, "    let mut s = String::new();")?;
    writeln!(file, "    decoder.read_to_string(&mut s).ok()?;")?;
    writeln!(file, "    Some(s)")?;
    writeln!(file, "}}")?;

    Ok(())
}

fn id_to_const_name(id: &str) -> String {
    id.replace(['.', '/', '-'], "_")
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect::<String>()
        .to_uppercase()
}
