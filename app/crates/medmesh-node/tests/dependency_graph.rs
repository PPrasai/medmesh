//! Machine-checks the forbidden dependency edges from `04_architecture.md` §3 over the real
//! Cargo workspace graph (04_architecture.md §5a: a `cargo metadata` walk, not `cargo-deny`).
//! This is invariant #7 made executable — see `.claude/scripts/check_dependency_graph.sh`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::process::Command;

use serde_json::Value;

/// (from, [targets forbidden as a *normal* dependency of `from`])
const FORBIDDEN: &[(&str, &[&str])] = &[
    (
        "medmesh-application",
        &[
            "medmesh-transport",
            "medmesh-transfer",
            "medmesh-pacs",
            "medmesh-ledger",
            "medmesh-storage",
            "libp2p",
            "sqlx",
            "reqwest",
            "axum",
        ],
    ),
    (
        "medmesh-protocol",
        &[
            "medmesh-application",
            "medmesh-storage",
            "medmesh-transport",
        ],
    ),
    ("medmesh-ledger", &["medmesh-storage"]),
    (
        "medmesh-transport",
        &[
            "medmesh-transfer",
            "medmesh-pacs",
            "medmesh-ledger",
            "medmesh-storage",
        ],
    ),
    (
        "medmesh-transfer",
        &[
            "medmesh-transport",
            "medmesh-pacs",
            "medmesh-ledger",
            "medmesh-storage",
        ],
    ),
    (
        "medmesh-pacs",
        &[
            "medmesh-transport",
            "medmesh-transfer",
            "medmesh-ledger",
            "medmesh-storage",
        ],
    ),
    (
        "medmesh-storage",
        &[
            "medmesh-transport",
            "medmesh-transfer",
            "medmesh-pacs",
            "medmesh-ledger",
        ],
    ),
];

fn workspace_manifest_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent() // crates/
        .expect("crates dir")
        .parent() // app/
        .expect("app dir")
        .join("Cargo.toml")
}

fn normal_deps_by_crate() -> HashMap<String, HashSet<String>> {
    let manifest = workspace_manifest_path();
    let output = Command::new("cargo")
        .args([
            "metadata",
            "--format-version=1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(&manifest)
        .output()
        .expect("failed to run cargo metadata");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let metadata: Value =
        serde_json::from_slice(&output.stdout).expect("invalid cargo metadata JSON");

    let mut edges = HashMap::new();
    for pkg in metadata["packages"].as_array().expect("packages array") {
        let name = pkg["name"].as_str().expect("package name").to_string();
        if !name.starts_with("medmesh-") {
            continue;
        }
        let deps = pkg["dependencies"]
            .as_array()
            .expect("dependencies array")
            .iter()
            .filter(|dep| dep["kind"].is_null()) // normal deps only; skip dev/build
            .map(|dep| dep["name"].as_str().expect("dep name").to_string())
            .collect();
        edges.insert(name, deps);
    }
    edges
}

#[test]
fn no_forbidden_dependency_edges() {
    let edges = normal_deps_by_crate();
    let mut violations = Vec::new();

    // core is the leaf: no dependency on any other medmesh-* crate.
    if let Some(core_deps) = edges.get("medmesh-core") {
        for d in core_deps.iter().filter(|d| d.starts_with("medmesh-")) {
            violations.push(format!("medmesh-core -> {d} (core must depend on nothing)"));
        }
    }

    for (from, forbidden_targets) in FORBIDDEN {
        let Some(deps) = edges.get(*from) else {
            continue;
        };
        for target in *forbidden_targets {
            if deps.contains(*target) {
                violations.push(format!(
                    "{from} -> {target} (forbidden edge, 04_architecture.md §3)"
                ));
            }
        }
    }

    assert!(
        violations.is_empty(),
        "forbidden dependency edges found:\n{}",
        violations.join("\n")
    );
}
