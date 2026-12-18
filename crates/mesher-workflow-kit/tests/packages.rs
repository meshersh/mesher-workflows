// Copyright 2026 Contextual, Inc. https://mesher.sh
// This notice may not be modified or removed.
// SPDX-License-Identifier: Apache-2.0

//! Every package in `mesher-workflows.json` passes the package rules that
//! mesher and the workflows catalog run (mesher-manifest's
//! `validate_package` and `validate_index`). JSON Schema checks and the
//! hooks' events are `scripts/check-packages.mjs`'s.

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
