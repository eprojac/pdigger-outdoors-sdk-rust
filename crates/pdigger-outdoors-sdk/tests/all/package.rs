//! The package as a whole: its files, its names, and the contract they follow.

use pdigger_outdoors_sdk::testing::make_visit;
use pdigger_outdoors_sdk::{ErrorCode, Names, VERSION, Visit, VisitReport};
use serde_json::json;

use crate::support::{items, load, read, root};

fn spec() -> String {
    read(root().join("spec/SDK-DESIGN.md"))
}

/// A part of the contract: from one heading to the next.
fn part(from: &str, to: &str) -> String {
    let spec = spec();
    let start = spec.find(from).unwrap();
    spec[start..start + spec[start..].find(to).unwrap()].to_owned()
}

/// The operations of the contract's table: name and path.
pub fn operations() -> Vec<(String, String)> {
    let table = part("### 3.3 ", "### 3.4 ");
    let rows = table.lines().filter_map(|line| line.strip_prefix("| ")?.split_once(" | `/"));
    rows.map(|(name, path)| (name.to_owned(), format!("/{}", path.split('`').next().unwrap()))).collect()
}

/// `listVisits` is `list_visits`.
fn snake(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

#[test]
fn the_version() {
    assert!(spec().contains(&format!("`pdigger-outdoors-sdk-rust/{VERSION}`")));
    assert!(read(root().join("CHANGELOG.md")).contains(&format!("## {VERSION} ")));
}

#[test]
fn the_files() {
    let folder = root().join("crates/pdigger-outdoors-sdk");
    let manifest = read(folder.join("Cargo.toml"));
    let listed = manifest.split_once("include = [").unwrap().1.split_once(']').unwrap().0;
    for name in listed.split('"').skip(1).step_by(2).filter(|name| !name.contains('*')) {
        assert!(folder.join(name).exists(), "{name}");
    }
    for name in ["LICENSE", "NOTICE", "CHANGELOG.md"] {
        assert!(listed.contains(&format!("\"{name}\"")), "{name}");
        assert_eq!(read(folder.join(name)), read(root().join(name)), "{name}");
    }
    assert!(read(root().join("LICENSE")).contains("Apache License"));
    assert!(read(root().join("NOTICE")).contains("Apache License"));
}

#[test]
fn the_dependencies_are_the_ones_named() {
    let manifest = read(root().join("crates/pdigger-outdoors-sdk/Cargo.toml"));
    let dependencies = manifest.split_once("[dependencies]\n").unwrap().1.split_once("\n\n").unwrap().0;
    let names: Vec<&str> = dependencies.lines().map(|line| line.split(' ').next().unwrap()).collect();
    assert_eq!(names, ["tokio", "reqwest", "serde", "serde_json", "futures", "flate2", "bytes", "log"]);
    let notice = read(root().join("NOTICE"));
    assert!(names.iter().all(|name| notice.contains(name)));
    assert!(manifest.contains("rust-version = \"1.88\""));
}

#[test]
fn every_operation_is_there() {
    let operations = operations();
    assert_eq!(operations.len(), 22);
    let api = read(root().join("crates/pdigger-outdoors-sdk/src/api.rs"));
    for (name, _) in &operations {
        assert!(
            api.contains(&format!("pub async fn {}(", snake(name)))
                || api.contains(&format!("pub fn {}(", snake(name)))
        );
    }
    let methods = api.matches("    pub async fn ").count() + api.matches("    pub fn ").count();
    assert_eq!(methods, 22);
    let index = load("api/INDEX.json");
    for (name, _) in &operations {
        assert!(items(&index["replies"]).iter().any(|reply| reply["operation"] == *name), "{name}");
    }
}

#[test]
fn simple_mode_is_the_same_for_a_unit_and_a_recording() {
    let table = part("### 2.1 ", "### 2.2 ");
    let mut calls: Vec<String> = Vec::new();
    for line in table.lines().filter(|line| line.starts_with("| `")) {
        for call in line.split('|').nth(1).unwrap().split('`').skip(1).step_by(2) {
            calls.extend(call.split_once('(').map(|(name, _)| name.to_owned()));
        }
    }
    assert!(calls.len() >= 14, "{calls:?}");
    let source = |name: &str| read(root().join(format!("crates/pdigger-outdoors-sdk/src/{name}.rs")));
    for (file, without) in [("yard", "summary"), ("blocking", "summary"), ("replay", "about save")] {
        let source = source(file);
        for call in calls.iter().filter(|call| !without.contains(call.as_str())) {
            let there = [format!("fn {call}("), format!("fn {call}<")].iter().any(|f| source.contains(f));
            assert!(there, "{file}: {call}");
        }
    }
}

#[test]
fn the_contract_names_every_code() {
    let spec = spec();
    let known = [
        ErrorCode::InvalidParam,
        ErrorCode::NotFound,
        ErrorCode::NoData,
        ErrorCode::MethodNotAllowed,
        ErrorCode::TooManyRequests,
        ErrorCode::Internal,
        ErrorCode::NotReady,
        ErrorCode::Forbidden,
        ErrorCode::Transport,
        ErrorCode::Decode,
        ErrorCode::StreamClosed,
        ErrorCode::Timeout,
        ErrorCode::WhichPlace,
    ];
    for code in known {
        assert!(spec.contains(&format!("`{code}`")), "{code}");
    }
}

#[test]
fn the_contract_names_every_column() {
    let table = part("**The row**", "### 6.3 ");
    let mut columns: Vec<&str> = Vec::new();
    for line in table.lines().filter(|line| line.starts_with("| `")) {
        columns.extend(line.split('|').nth(1).unwrap().split('`').skip(1).step_by(2));
    }
    columns.sort_unstable();
    let visit = Visit::from_value(&make_visit(json!({}))).unwrap();
    let row = VisitReport::new(visit, Names::default()).to_value();
    assert_eq!(row.as_object().unwrap().keys().collect::<Vec<_>>(), columns);
}

#[test]
fn the_contract_names_the_address() {
    for words in ["`http://outdoors-orin.local:8130`", "`PDIGGER_OUTDOORS_URL`"] {
        assert!(spec().contains(words), "{words}");
    }
}
