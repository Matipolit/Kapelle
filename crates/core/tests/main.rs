//! Every integration test of kapelle-core, in one binary: each file of
//! tests/ is a module of it. One binary instead of one a file, each with the
//! whole of kapelle-core linked in, keeps a build of the tests about 170 MB
//! instead of about 5 GB, and links once.
//!
//!   cargo test -p kapelle-core --test integration service_turns::
//!
//! runs one file's tests (a filter is a part of the test's name, which
//! begins with its file's).

mod common;
mod machine_common;

mod adapter;
mod agy_adapter;

mod codex_adapter;
mod codex_server;
mod live;
mod live_antigravity;
mod live_review;
mod live_review_agents;
mod machine_jobs;
mod machine_link;
mod machine_serve;
mod machine_screen;
mod machine_service;
mod machine_tools;
mod service_access;
mod service_attached;
mod service_codex;
mod service_codex_pc;
mod service_compaction;
mod service_files;
mod service_import;
mod service_lifetime;
mod service_machines;
mod service_mcp;
mod service_moving;
mod service_notify;
mod service_own_machine;
mod service_pasted;
mod service_profiles;
mod service_queue;
mod service_machine_jobs;
mod service_machine_turns;
mod service_requests;
mod service_resume;
mod service_review;
mod service_review_agents;
mod service_scratch;
mod service_search;
mod service_secrets;
mod service_sections;
mod service_tasks;
mod service_turns;
mod service_usability;
mod service_usage;
mod service_windows;
mod tools_files;
mod tools_search;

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
