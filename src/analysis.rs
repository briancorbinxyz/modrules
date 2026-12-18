//! One crate target's module graph, its uses of other crates, and what the run could not see.

use crate::diagnostics::{Diagnostic, Gap};
use crate::graph::{Evidence, Graph};
use crate::index::{Index, Pos, Span};
use crate::symbol::{module_path, Target};
use regex::Regex;
use scip::types::symbol_information::Kind;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::LazyLock;

/// A place in the source, one-based for printing.
#[derive(Clone, Debug)]
pub struct Place {
    pub file: String,
    pub line: i32,
}

impl std::fmt::Display for Place {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(out, "{}:{}", self.file, self.line + 1)
    }
}

/// What the run could not see in one target, each with where.
#[derive(Default)]
pub struct BlindSpots {
    /// `#[cfg]`'d-out regions rust-analyzer didn't analyse, by the cfg that turned them off.
    pub cfg_out: BTreeMap<String, Vec<Place>>,
    /// Uses rust-analyzer still resolved by path inside cfg'd-out code: seen, but not type-checked.
    pub cfg_out_uses: usize,
    /// Uses only in `#[cfg(test)]` code, left out of the graph unless tests are asked for.
    pub test_uses: usize,
    pub not_expanded: Vec<(Place, String)>,
    pub unresolved: Vec<(Place, String)>,
    /// Local `macro_rules!` whose bodies name crate paths, and the calls of them.
    pub macro_bodies: Vec<Place>,
    /// Each call of such a macro, with the macro's name (`connect_db!`).
    pub macro_calls: Vec<(Place, String)>,
    /// Calls through a trait (generic or `dyn`): the edge goes to the trait, never to an impl.
    pub trait_calls: usize,
    pub glob_imports: Vec<Place>,
    pub includes: Vec<Place>,
    /// `#[path]` modules: a file that is a module of several crates is indexed for one of them.
    pub path_modules: Vec<Place>,
    /// Uses of this crate's own items in modules the index has no definition of.
    pub undefined: Vec<Place>,
    /// The indexing run had every feature on, so the cfg'd-out regions exclude feature-only ones.
    pub all_features: bool,
}

pub struct Analysis {
    pub target: Target,
    pub graph: Graph,
    /// Uses of other crates' items, as `crate_name::path::Item`, from which module.
    pub outside: Vec<(String, String, Evidence)>,
    pub blind: BlindSpots,
}

pub fn targets(index: &Index) -> BTreeSet<Target> {
    index.modules.values().flatten().map(|def| def.target.clone()).collect()
}

/// What a run takes in: test code, and which features the indexing run turned on.
#[derive(Clone, Copy, Default)]
pub struct Scope {
    pub with_tests: bool,
    /// The indexing run had every feature on. The diagnostics run can't take features, so it
    /// still reports code behind a feature as off; that code was analysed after all.
    pub all_features: bool,
}

pub fn analyse(index: &Index, diagnostics: &[Diagnostic], target: &Target, scope: Scope) -> Analysis {
    let with_tests = scope.with_tests;
    let files: BTreeSet<&str> = files_of(index, target);
    let cfg_out = cfg_out_regions(index, diagnostics, &files, scope.all_features);
    let test_code = crate::testcode::regions(index, diagnostics);
    let blind = BlindSpots { all_features: scope.all_features, ..BlindSpots::default() };
    let mut analysis = Analysis { target: target.clone(), graph: Graph::default(), outside: Vec::new(), blind };
    for def in index.modules.values().flatten().filter(|def| def.target == *target) {
        analysis.graph.add_module(&module_path(&def.module));
    }
    for reference in index.references.iter().filter(|reference| files.contains(reference.file.as_str())) {
        let Some(from) = index.module_at(&reference.file, reference.pos, Some(target)) else { continue };
        if from.target != *target || reference.to.is_module {
            continue;
        }
        let inside = |regions: &[(String, Span)]| regions.iter().any(|(file, span)| *file == reference.file && span.contains(reference.pos));
        if inside(&test_code) {
            analysis.blind.test_uses += 1;
            if !with_tests {
                continue;
            }
        }
        let in_cfg_out = inside(&cfg_out);
        let evidence = Evidence { file: reference.file.clone(), line: reference.pos.line, item: reference.to.item.clone(), cfg_out: in_cfg_out };
        let from_path = module_path(&from.module);
        if is_trait_method(index, &reference.symbol) {
            analysis.blind.trait_calls += 1;
        }
        if in_cfg_out {
            analysis.blind.cfg_out_uses += 1;
        }
        let module_indexed = index.modules.values().flatten().any(|def| def.target == *target && def.module == reference.to.module);
        if reference.to.target == *target && !module_indexed {
            analysis.blind.undefined.push(Place { file: reference.file.clone(), line: reference.pos.line });
        }
        if reference.to.target == *target {
            let to_path = module_path(&reference.to.module);
            if to_path != from_path {
                analysis.graph.add_edge(&from_path, &to_path, evidence);
            }
        } else if reference.to.target.package != target.package || reference.to.target.kind == "lib" {
            analysis.outside.push((from_path, outside_path(reference), evidence));
        }
    }
    collect_diagnostics(&mut analysis.blind, diagnostics, &files, &cfg_out);
    let shown_code: &[(String, Span)] = if with_tests { &[] } else { &test_code };
    collect_macros(&mut analysis.blind, index, &files, shown_code);
    collect_text(&mut analysis.blind, index, &files);
    analysis
}

fn files_of<'a>(index: &'a Index, target: &Target) -> BTreeSet<&'a str> {
    index
        .modules
        .iter()
        .filter(|(_, defs)| defs.iter().any(|def| def.target == *target))
        .map(|(file, _)| file.as_str())
        .collect()
}

/// Regions rust-analyzer reports inactive and indexed nothing in. The SCIP run turns `cfg(test)`
/// on and the diagnostics run doesn't, so a region that holds definitions was analysed after all.
/// With every feature on, so was a region off only because features are disabled.
fn cfg_out_regions(index: &Index, diagnostics: &[Diagnostic], files: &BTreeSet<&str>, all_features: bool) -> Vec<(String, Span)> {
    let no_definitions = Vec::new();
    diagnostics
        .iter()
        .filter(|diagnostic| files.contains(diagnostic.file.as_str()))
        .filter_map(|diagnostic| match &diagnostic.gap {
            Gap::CfgOut(reason) if reason != "test is disabled" && !(all_features && only_features_off(reason)) => {
                let definitions = index.definitions.get(&diagnostic.file).unwrap_or(&no_definitions);
                let analysed = definitions.iter().any(|pos: &Pos| diagnostic.span.contains(*pos));
                (!analysed).then(|| (diagnostic.file.clone(), diagnostic.span))
            }
            _ => None,
        })
        .collect()
}

/// Whether rust-analyzer's reason for an inactive region is only that features are disabled:
/// `feature = "a" is disabled`, or `feature = "a", feature = "b" and feature = "c" are disabled`.
fn only_features_off(reason: &str) -> bool {
    let Some(atoms) = reason.strip_suffix(" is disabled").or_else(|| reason.strip_suffix(" are disabled")) else {
        return false;
    };
    static FEATURE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"^feature = "(?<name>[^"]*)"$"#).expect("the feature pattern compiles"));
    let feature = &*FEATURE;
    !atoms.contains(" enabled") && atoms.split(" and ").flat_map(|part| part.split(", ")).all(|atom| feature.is_match(atom))
}

fn is_trait_method(index: &Index, symbol: &str) -> bool {
    let Some(owner_end) = symbol.rfind('#') else { return false };
    if owner_end + 1 == symbol.len() {
        return false;
    }
    let owner = &symbol[..=owner_end];
    matches!(index.kinds.get(owner), Some(Kind::Trait)) && !owner.contains("impl#")
}

fn outside_path(reference: &crate::index::Reference) -> String {
    let krate = reference.to.target.package.replace('-', "_");
    let mut parts = vec![krate];
    parts.extend(reference.to.module.iter().cloned());
    if !reference.to.item.is_empty() {
        parts.push(reference.to.item.clone());
    }
    parts.join("::")
}

fn collect_diagnostics(blind: &mut BlindSpots, diagnostics: &[Diagnostic], files: &BTreeSet<&str>, cfg_out: &[(String, Span)]) {
    for diagnostic in diagnostics.iter().filter(|diagnostic| files.contains(diagnostic.file.as_str())) {
        let place = Place { file: diagnostic.file.clone(), line: diagnostic.span.start.line };
        match &diagnostic.gap {
            Gap::CfgOut(reason) => {
                let counted = cfg_out.iter().any(|(file, span)| *file == diagnostic.file && span.start == diagnostic.span.start);
                if counted {
                    blind.cfg_out.entry(reason.clone()).or_default().push(place);
                }
            }
            Gap::NotExpanded(message) => blind.not_expanded.push((place, message.clone())),
            Gap::Unresolved(message) => blind.unresolved.push((place, message.clone())),
        }
    }
}

/// A `macro_rules!` body that names a path (`$crate::x`, `std::thread::sleep`) makes uses at each
/// call that the index attributes to no one: rust-analyzer resolves no tokens inside the body.
fn collect_macros(blind: &mut BlindSpots, index: &Index, files: &BTreeSet<&str>, left_out: &[(String, Span)]) {
    let in_left_out = |file: &str, pos: Pos| left_out.iter().any(|(in_file, span)| in_file == file && span.contains(pos));
    let crate_path = Regex::new(r"(?<root>\$crate|\b[A-Za-z_][A-Za-z0-9_]*)\s*::\s*[A-Za-z_]").expect("the path pattern compiles");
    let mut naming: HashSet<&str> = HashSet::new();
    for def in index.macros.iter().filter(|def| files.contains(def.file.as_str()) && !in_left_out(&def.file, def.span.start)) {
        let body = read_span(&index.root, &def.file, def.span);
        if crate_path.is_match(&body) {
            naming.insert(def.symbol.as_str());
            blind.macro_bodies.push(Place { file: def.file.clone(), line: def.span.start.line });
        }
    }
    for reference in index.references.iter().filter(|reference| naming.contains(reference.symbol.as_str())) {
        if files.contains(reference.file.as_str()) && !in_left_out(&reference.file, reference.pos) {
            let place = Place { file: reference.file.clone(), line: reference.pos.line };
            blind.macro_calls.push((place, format!("{}!", reference.to.item)));
        }
    }
}

fn collect_text(blind: &mut BlindSpots, index: &Index, files: &BTreeSet<&str>) {
    let glob = Regex::new(r"^\s*(?<visibility>pub(\([^)]*\))?\s+)?use\s[^;]*\*").expect("the glob pattern compiles");
    let include = Regex::new(r"\binclude!\s*\(").expect("the include pattern compiles");
    let path_attribute = Regex::new(r"#\[\s*path\s*=").expect("the path pattern compiles");
    for file in files {
        let text = std::fs::read_to_string(format!("{}/{file}", index.root)).unwrap_or_default();
        for (line, content) in text.lines().enumerate() {
            let place = || Place { file: file.to_string(), line: line as i32 };
            if glob.is_match(content) {
                blind.glob_imports.push(place());
            }
            if include.is_match(content) {
                blind.includes.push(place());
            }
            if path_attribute.is_match(content) {
                blind.path_modules.push(place());
            }
        }
    }
}

fn read_span(root: &str, file: &str, span: Span) -> String {
    let text = std::fs::read_to_string(format!("{root}/{file}")).unwrap_or_default();
    let first = span.start.line as usize;
    let count = (span.end.line - span.start.line) as usize + 1;
    text.lines().skip(first).take(count).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_off_only_for_features_is_feature_only() {
        assert!(only_features_off(r#"feature = "fast" is disabled"#));
        assert!(only_features_off(r#"feature = "a", feature = "b" and feature = "c" are disabled"#));
    }

    #[test]
    fn a_region_off_for_a_target_or_an_enabled_feature_is_not() {
        assert!(!only_features_off(r#"target_os = "windows" is disabled"#));
        assert!(!only_features_off(r#"feature = "a" and unix are disabled"#));
        assert!(!only_features_off(r#"feature = "a" is enabled"#));
        assert!(!only_features_off(r#"feature = "std" is enabled and feature = "a" is disabled"#));
        assert!(!only_features_off("test is disabled"));
    }
}
