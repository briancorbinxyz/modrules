//! End to end on `fixtures/layered`, whose answers are known. These run rust-analyzer, so they
//! are ignored by default: `RUST_ANALYZER=/path/to/rust-analyzer cargo test -- --ignored`.

use std::process::Command;

fn modrules(extra: &[&str]) -> String {
    let root = env!("CARGO_MANIFEST_DIR");
    let output = Command::new(env!("CARGO_BIN_EXE_modrules"))
        .args(["--rules", &format!("{root}/examples/fixture-layers.toml")])
        .args(extra)
        .arg(format!("{root}/fixtures/layered"))
        .output()
        .expect("modrules runs");
    let printed = String::from_utf8_lossy(&output.stdout).to_string();
    assert!(printed.contains("== layered (lib)"), "modrules printed no report:\n{printed}\n{}", String::from_utf8_lossy(&output.stderr));
    printed
}

#[test]
#[ignore = "runs rust-analyzer"]
fn default_features_leave_the_fast_path_out() {
    let printed = modrules(&[]);
    assert!(printed.contains("src/domain/order.rs:22 uses warm, in cfg'd-out code"), "{printed}");
    assert!(printed.contains("1 #[cfg]'d-out regions not analysed (default features"), "{printed}");
    assert!(printed.contains(r#"off because feature = "fast" is disabled: 1 at src/domain/order.rs:19"#), "{printed}");
}

#[test]
#[ignore = "runs rust-analyzer"]
fn all_features_analyse_the_fast_path() {
    let printed = modrules(&["--all-features"]);
    assert!(printed.contains("src/domain/order.rs:22 uses warm\n"), "{printed}");
    assert!(printed.contains("0 #[cfg]'d-out regions not analysed (all features on"), "{printed}");
    assert!(!printed.contains("in cfg'd-out code"), "{printed}");
}

#[test]
#[ignore = "runs rust-analyzer"]
fn a_macro_body_blind_spot_names_the_macro_at_each_call() {
    let printed = modrules(&[]);
    assert!(printed.contains("their 1 calls make uses this run cannot see: connect_db! at src/domain/order.rs:16"), "{printed}");
}
