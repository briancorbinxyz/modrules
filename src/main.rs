//! modrules: module cycles and layer rules for a Rust crate, on fully resolved names, on stable.
//!
//! It runs `rust-analyzer scip` for the resolved uses and `rust-analyzer diagnostics` for what
//! rust-analyzer could not analyse, and prints both: the findings, and the blind spots behind them.

mod analysis;
mod diagnostics;
mod graph;
mod index;
mod report;
mod rules;
mod symbol;
mod testcode;
mod tiers;

use anyhow::{bail, Context};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Instant;

struct Options {
    crate_dir: PathBuf,
    rules: Option<PathBuf>,
    package: Option<String>,
    target: Option<String>,
    work: PathBuf,
    reuse: bool,
    rust_analyzer: String,
    show: usize,
    with_tests: bool,
    edges: bool,
    all_features: bool,
    tiers: Option<PathBuf>,
}

fn options() -> anyhow::Result<Options> {
    let mut args = std::env::args().skip(1);
    let mut options = Options {
        crate_dir: PathBuf::from("."),
        rules: None,
        package: None,
        target: None,
        work: std::env::temp_dir().join(format!("modrules-{}", std::process::id())),
        reuse: false,
        rust_analyzer: std::env::var("RUST_ANALYZER").unwrap_or_else(|_| "rust-analyzer".into()),
        show: 3,
        with_tests: false,
        edges: false,
        all_features: false,
        tiers: None,
    };
    while let Some(arg) = args.next() {
        let mut value = || args.next().with_context(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--rules" => options.rules = Some(value()?.into()),
            "--package" => options.package = Some(value()?),
            "--target" => options.target = Some(value()?),
            "--work" => options.work = value()?.into(),
            "--reuse" => options.reuse = true,
            "--tests" => options.with_tests = true,
            "--edges" => options.edges = true,
            "--all-features" => options.all_features = true,
            "--tiers" => options.tiers = Some(value()?.into()),
            "--show" => options.show = value()?.parse()?,
            "-h" | "--help" => {
                println!("usage: modrules [--rules FILE] [--package P] [--target 'lib'|'bin NAME'] [--work DIR [--reuse]] [--show N] [--tests] [--edges] [--all-features] [--tiers TIERS_TOML] [CRATE_DIR]");
                std::process::exit(0);
            }
            other if other.starts_with('-') => bail!("unknown option {other}"),
            other => options.crate_dir = other.into(),
        }
    }
    Ok(options)
}

/// The cargo settings `rust-analyzer scip --config-path` reads, in rust-analyzer's own config
/// shape: none for the workspace's default features, or every feature of every package.
fn cargo_config(all_features: bool) -> Option<&'static str> {
    all_features.then_some(r#"{"cargo":{"features":"all"}}"#)
}

/// The arguments of the indexing run, with the cargo settings file when there is one.
fn scip_args(out: &Path, config: Option<&Path>) -> Vec<String> {
    let mut args = vec!["scip".to_string(), ".".to_string(), "--output".to_string(), out.to_string_lossy().to_string()];
    if let Some(config) = config {
        args.extend(["--config-path".to_string(), config.to_string_lossy().to_string()]);
    }
    args
}

/// Whether rust-analyzer's symbols name crate targets. Older rust-analyzers (Rust 1.100.0's
/// component among them) write `layered 0.1.0 infra/db/write().`, with no `lib/` before the
/// modules, so every module would be read as a target.
fn names_targets(targets: &std::collections::BTreeSet<symbol::Target>) -> bool {
    const KINDS: [&str; 6] = ["lib", "bin", "test", "example", "bench", "custom-build"];
    targets.iter().any(|target| KINDS.contains(&target.kind.as_str()))
}

fn rust_analyzer(options: &Options, args: &[&str], out: &Path) -> anyhow::Result<()> {
    if options.reuse && out.exists() {
        return Ok(());
    }
    let output = Command::new(&options.rust_analyzer)
        .args(args)
        .current_dir(&options.crate_dir)
        .output()
        .with_context(|| format!("running {}", options.rust_analyzer))?;
    if args[0] == "diagnostics" {
        std::fs::write(out, &output.stdout)?;
        std::fs::write(out.with_extension("stderr"), &output.stderr)?;
    } else if !output.status.success() {
        bail!("rust-analyzer {} failed: {}", args[0], String::from_utf8_lossy(&output.stderr));
    }
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let options = options()?;
    let rules = match &options.rules {
        Some(path) => rules::Rules::read(path)?,
        None => rules::Rules::default(),
    };
    std::fs::create_dir_all(&options.work)?;
    let scip = options.work.join("index.scip");
    let diagnostics_file = options.work.join("diagnostics.txt");
    let started = Instant::now();
    let config = match cargo_config(options.all_features) {
        Some(settings) => {
            let path = options.work.join("rust-analyzer.json");
            std::fs::write(&path, settings)?;
            Some(path)
        }
        None => None,
    };
    let scip_args = scip_args(&scip, config.as_deref());
    let scip_args: Vec<&str> = scip_args.iter().map(String::as_str).collect();
    std::thread::scope(|scope| -> anyhow::Result<()> {
        let indexing = scope.spawn(|| rust_analyzer(&options, &scip_args, &scip));
        rust_analyzer(&options, &["diagnostics", "."], &diagnostics_file)?;
        indexing.join().expect("the indexing thread finishes")
    })?;
    let analysed_in = started.elapsed();
    let index = index::read(&scip)?;
    if !names_targets(&analysis::targets(&index)) {
        bail!(
            "{}'s index names no crate targets (lib/, bin/NAME/): its symbols are in an older form. \
             modrules needs a rust-analyzer from 2026-11-23 or later; set RUST_ANALYZER to one",
            options.rust_analyzer
        );
    }
    let diagnostics = diagnostics::parse(&std::fs::read_to_string(&diagnostics_file)?, &index.root);
    if let Some(tier_file) = &options.tiers {
        let tier_rules: tiers::TierRules = toml::from_str(&std::fs::read_to_string(tier_file)?)?;
        let checked = Instant::now();
        let test_code = testcode::regions(&index, &diagnostics);
        let report = tiers::check(&index, &tier_rules, &test_code);
        let broken = tiers::print(&report, options.show);
        println!("rust-analyzer ran in {:.1} s; the tiers check in {:.1} s", analysed_in.as_secs_f64(), checked.elapsed().as_secs_f64());
        std::process::exit(if broken > 0 { 1 } else { 0 });
    }
    let package = rules.package.clone().or(options.package.clone());
    let target = rules.target.clone().or(options.target.clone());
    let mut broken = 0;
    for chosen in analysis::targets(&index) {
        if package.as_ref().is_some_and(|name| *name != chosen.package) {
            continue;
        }
        let kind_and_name = format!("{} {}", chosen.kind, chosen.name);
        let wanted = match &target {
            Some(wanted) => *wanted == chosen.kind || *wanted == kind_and_name,
            None => chosen.kind == "lib" || chosen.kind == "bin",
        };
        if !wanted {
            continue;
        }
        let analysed = analysis::analyse(&index, &diagnostics, &chosen, analysis::Scope { with_tests: options.with_tests, all_features: options.all_features });
        broken += report::print(&analysed, &rules, options.show);
        if options.edges {
            for ((from, to), evidence) in &analysed.graph.edges {
                println!("edge {} {from} -> {to} {}", analysed.target.label(), evidence.len());
            }
        }
    }
    println!(
        "rust-analyzer ran in {:.1} s; the checks in {:.1} s",
        analysed_in.as_secs_f64(),
        (started.elapsed() - analysed_in).as_secs_f64()
    );
    if !options.reuse {
        std::fs::remove_dir_all(&options.work).ok();
    }
    std::process::exit(if broken > 0 { 1 } else { 0 });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target(kind: &str) -> symbol::Target {
        symbol::Target { package: "layered".into(), kind: kind.into(), name: String::new() }
    }

    #[test]
    fn an_index_whose_symbols_name_targets_is_read() {
        assert!(names_targets(&[target("lib"), target("test")].into()));
    }

    #[test]
    fn an_index_in_the_older_symbol_form_is_refused() {
        assert!(!names_targets(&[target("infra"), target("domain")].into()));
    }

    #[test]
    fn default_features_pass_no_cargo_settings() {
        assert_eq!(cargo_config(false), None);
        assert_eq!(scip_args(Path::new("/w/index.scip"), None), ["scip", ".", "--output", "/w/index.scip"]);
    }

    #[test]
    fn all_features_pass_a_cargo_settings_file_to_the_indexing_run() {
        assert_eq!(cargo_config(true), Some(r#"{"cargo":{"features":"all"}}"#));
        let args = scip_args(Path::new("/w/index.scip"), Some(Path::new("/w/rust-analyzer.json")));
        assert_eq!(args, ["scip", ".", "--output", "/w/index.scip", "--config-path", "/w/rust-analyzer.json"]);
    }
}
