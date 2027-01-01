// Copyright 2027 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! Every package in `mesher-workflows.json` passes the package rules that
//! mesher and the workflows catalog run (mesher-manifest's
//! `validate_package` and `validate_index`). JSON Schema checks and the
//! intakes' events are `scripts/check-packages.mjs`'s.

use std::fs;
use std::path::{Path, PathBuf};

use mesher_manifest::package::{NoCatalog, validate_index, validate_package};
use mesher_manifest::{McpDef, McpRevision, SchemaError, SchemaValidator};
use serde_json::Value;

/// Takes every schema: the JSON Schema checks run in check-packages.mjs.
struct AnySchema;

impl SchemaValidator for AnySchema {
    fn validate_manifest(&self, _: &Value) -> Vec<SchemaError> {
        Vec::new()
    }

    fn validate_mcp(&self, _: McpRevision, _: McpDef, _: &Value) -> Vec<SchemaError> {
        Vec::new()
    }

    fn compile(&self, _: &Value) -> Vec<SchemaError> {
        Vec::new()
    }

    fn validate_instance(&self, _: &Value, _: &Value) -> Vec<SchemaError> {
        Vec::new()
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn json(path: &Path) -> Value {
    serde_json::from_slice(&fs::read(path).unwrap()).unwrap()
}

#[test]
fn every_package_passes_the_package_rules() {
    let index = json(&root().join("mesher-workflows.json"));
    assert_eq!(validate_index(&index), Vec::new());
    let packages = index["workflows"].as_array().unwrap();
    assert_eq!(packages.len(), 10);
    for entry in packages {
        let path = root().join(entry["package"].as_str().unwrap());
        let dir = path.parent().unwrap().to_owned();
        let files = move |name: &str| fs::read(dir.join(name)).ok();
        let violations = validate_package(&json(&path), &files, &AnySchema, &NoCatalog);
        assert_eq!(violations, Vec::new(), "{}", path.display());
    }
}

/// The manifest at `path` with `icons` as its `"icons"` line, which goes
/// after `"version"` when it has none.
fn with_icons(text: &str, icons: &Value) -> String {
    let line = format!("  \"icons\": {icons},");
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| !l.starts_with("  \"icons\": "))
        .map(str::to_owned)
        .collect();
    let version = lines
        .iter()
        .position(|l| l.starts_with("  \"version\": "))
        .unwrap();
    lines.insert(version + 1, line);
    lines.join("\n") + "\n"
}

/// Every manifest's `icons` is its package's icon, as `icon::icons` makes
/// it: mesher shows a workflow's icon from its manifest, and the catalog
/// lists only a workflow with one. `MESHER_WRITE_ICONS=1` writes them. The
/// component embeds manifest.json as it is (`mesher_sdk::manifest!`), so a
/// build after that carries the same icons.
#[test]
fn every_manifest_carries_its_package_icon() {
    let write = std::env::var_os("MESHER_WRITE_ICONS").is_some();
    let index = json(&root().join("mesher-workflows.json"));
    for entry in index["workflows"].as_array().unwrap() {
        let path = root().join(entry["package"].as_str().unwrap());
        let package = json(&path);
        let dir = path.parent().unwrap();
        let svg = fs::read(dir.join(package["icon"].as_str().unwrap())).unwrap();
        let icons = mesher_workflow_kit::icon::icons(&svg);
        let manifest = dir.join(package["manifest"].as_str().unwrap());
        if write {
            let text = fs::read_to_string(&manifest).unwrap();
            fs::write(&manifest, with_icons(&text, &icons)).unwrap();
        }
        assert_eq!(json(&manifest)["icons"], icons, "{}", manifest.display());
    }
}

#[test]
fn icons_go_after_the_version_once() {
    let icons = serde_json::json!([{"src": "data:,"}]);
    let fresh = with_icons("{\n  \"version\": \"1\",\n  \"x\": 1\n}\n", &icons);
    let line = "  \"icons\": [{\"src\":\"data:,\"}],";
    assert_eq!(
        fresh,
        format!("{{\n  \"version\": \"1\",\n{line}\n  \"x\": 1\n}}\n")
    );
    assert_eq!(with_icons(&fresh, &icons), fresh);
}
