//! Every integration test of the app, in one binary: each file of tests/ is
//! a module of it, as kapelle-core's are (one binary links once and is
//! built once a version, not once a file).
//!
//!   cargo test -p kapelle --test integration machine::
//!
//! runs one file's tests (a filter is a part of the test's name, which
//! begins with its file's).

mod common;

mod add_project;
mod antigravity_live;
mod codex_live;
mod headless;
mod machine;
mod machine_live;
mod seed_pc;
mod start;

/// With autotests off, a file put in tests/ is built only as a module here.
#[test]
fn every_file_of_tests_is_a_module() {
    let main = include_str!("main.rs");
    for entry in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/tests")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_stem().unwrap().to_str().unwrap();
        if path.extension().is_some_and(|ext| ext == "rs") && name != "main" {
            assert!(main.contains(&format!("\nmod {name};\n")), "tests/{name}.rs isn't a module of tests/main.rs");
        }
    }
}
