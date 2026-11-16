//! Shared helpers: the official ADF JSON schema validator.
#![allow(dead_code)]

use std::sync::OnceLock;

use jsonschema::Validator;
use serde_json::Value;

/// Version of `@atlaskit/adf-schema` the vendored `adf-full.json` came from.
pub const SCHEMA_VERSION: &str = "57.7.44";

fn validator() -> &'static Validator {
    static V: OnceLock<Validator> = OnceLock::new();
    V.get_or_init(|| {
        let schema: Value =
            serde_json::from_str(include_str!("../fixtures/adf-full.json")).expect("schema json");
        jsonschema::validator_for(&schema).expect("schema compiles")
    })
}

/// Validates against the official full ADF schema; `Err` lists every violation.
pub fn validate(doc: &Value) -> Result<(), String> {
    let errs: Vec<String> = validator()
        .iter_errors(doc)
        .map(|e| format!("{} at {}", e, e.instance_path()))
        .take(8)
        .collect();
    if errs.is_empty() {
        Ok(())
    } else {
        Err(errs.join("\n"))
    }
}

pub fn assert_valid(doc: &Value) {
    if let Err(e) = validate(doc) {
        panic!(
            "ADF schema {SCHEMA_VERSION} rejected the document:\n{e}\n{}",
            serde_json::to_string_pretty(doc).unwrap()
        );
    }
}
