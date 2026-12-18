//! Prints one target's findings, then its blind spots, each with where.

use crate::analysis::{Analysis, BlindSpots, Place};
use crate::graph::{parent_child, Evidence, Graph};
use crate::rules::Rules;

/// Prints the target's report and returns how many rule breaks it found.
pub fn print(analysis: &Analysis, rules: &Rules, show: usize) -> usize {
    let graph = &analysis.graph;
    let uses: usize = graph.edges.values().map(Vec::len).sum();
    println!(
        "== {}: {} modules, {} module edges from {} uses, {} uses of other crates",
        analysis.target.label(),
        graph.modules.len(),
        graph.edges.len(),
        uses,
        analysis.outside.len()
    );
    print_cycles(graph, rules, show);
    let broken = print_breaks(analysis, rules, show);
    print_blind(&analysis.blind, show);
    println!();
    broken
}

fn print_cycles(graph: &Graph, rules: &Rules, show: usize) {
    let checked = |from: &str, to: &str| !rules.ignored(from) && !rules.ignored(to);
    let all = graph.cycles(&checked);
    let across = |from: &str, to: &str| checked(from, to) && !parent_child(from, to);
    let without_nesting = graph.cycles(&across);
    let sizes = |components: &[Vec<String>]| components.iter().map(|component| component.len().to_string()).collect::<Vec<_>>().join(", ");
    println!(
        "cycles: {} groups of modules [{}]; between non-nested modules: {} groups [{}]",
        all.len(),
        sizes(&all),
        without_nesting.len(),
        sizes(&without_nesting)
    );
    for (number, component) in without_nesting.iter().enumerate().take(show) {
        println!("  [{}] {} modules, not through a parent/child edge: {}", number + 1, component.len(), shorten(component, 6));
        print_path(graph, &graph.shortest_cycle(component, &across));
    }
    let nested_only: Vec<&Vec<String>> =
        all.iter().filter(|component| !without_nesting.iter().any(|other| other.iter().all(|m| component.contains(m)))).collect();
    for component in nested_only.iter().take(show) {
        println!("  [parent/child] {} modules: {}", component.len(), shorten(component, 6));
        print_path(graph, &graph.shortest_cycle(component, &checked));
    }
}

fn print_path(graph: &Graph, path: &[String]) {
    for (at, from) in path.iter().enumerate() {
        let to = &path[(at + 1) % path.len()];
        let evidence = &graph.edges[&(from.clone(), to.clone())];
        println!("      {from} -> {to}   {} ({} uses)", describe(&evidence[0]), evidence.len());
    }
}

fn describe(evidence: &Evidence) -> String {
    let cfg = if evidence.cfg_out { ", in cfg'd-out code" } else { "" };
    format!("{}:{} uses {}{cfg}", evidence.file, evidence.line + 1, evidence.item)
}

fn shorten(modules: &[String], limit: usize) -> String {
    let mut shown = modules.iter().take(limit).cloned().collect::<Vec<_>>().join(", ");
    if modules.len() > limit {
        shown.push_str(&format!(", and {} more", modules.len() - limit));
    }
    shown
}

fn print_breaks(analysis: &Analysis, rules: &Rules, show: usize) -> usize {
    let inside = analysis.graph.edges.iter().map(|((from, to), evidence)| (from, to, evidence.as_slice()));
    let mut breaks: Vec<(String, String, String, Vec<&Evidence>)> = Vec::new();
    for (from, to, evidence) in inside {
        if let Some(why) = rules.broken(from, to) {
            breaks.push((from.clone(), to.clone(), why, evidence.iter().collect()));
        }
    }
    for (from, to, evidence) in &analysis.outside {
        if let Some(why) = rules.broken(from, to) {
            breaks.push((from.clone(), to.clone(), why, vec![evidence]));
        }
    }
    if rules.layers.is_empty() && rules.forbid.is_empty() {
        return 0;
    }
    println!("rule breaks: {}", breaks.len());
    for (from, to, why, evidence) in breaks.iter().take(show * 4) {
        println!("  {from} -> {to}: {why}");
        for seen in evidence.iter().take(show) {
            println!("      {}", describe(seen));
        }
    }
    breaks.len()
}

fn places(places: &[Place], show: usize) -> String {
    let mut shown = places.iter().take(show).map(ToString::to_string).collect::<Vec<_>>().join(", ");
    if places.len() > show {
        shown.push_str(", …");
    }
    shown
}

fn print_blind(blind: &BlindSpots, show: usize) {
    println!("blind spots, what this run could not see:");
    let regions: usize = blind.cfg_out.values().map(Vec::len).sum();
    if blind.all_features {
        println!("  {regions} #[cfg]'d-out regions not analysed (all features on, this host's target)");
        println!("    code off only when a feature is on (`not(feature = …)`) is not counted: the diagnostics run takes no features");
    } else {
        println!("  {regions} #[cfg]'d-out regions not analysed (default features, this host's target; --all-features turns every feature on)");
    }
    let mut reasons: Vec<(&String, &Vec<Place>)> = blind.cfg_out.iter().collect();
    reasons.sort_by_key(|(_, at)| std::cmp::Reverse(at.len()));
    for (reason, at) in reasons.iter().take(show + 2) {
        println!("      off because {reason}: {} at {}", at.len(), places(at, show));
    }
    if reasons.len() > show + 2 {
        let rest: usize = reasons.iter().skip(show + 2).map(|(_, at)| at.len()).sum();
        println!("      and {rest} more, under {} other cfgs", reasons.len() - show - 2);
    }
    if blind.test_uses > 0 {
        println!("  {} uses in #[cfg(test)] code are left out (--tests puts them in)", blind.test_uses);
    }
    if blind.cfg_out_uses > 0 {
        println!("    {} uses inside them were resolved by path alone and are counted, marked cfg'd-out", blind.cfg_out_uses);
    }
    let not_expanded: Vec<Place> = blind.not_expanded.iter().map(|(place, _)| place.clone()).collect();
    println!("  {} macro calls not expanded{}", not_expanded.len(), at_places(&not_expanded, show));
    let unresolved: Vec<Place> = blind.unresolved.iter().map(|(place, _)| place.clone()).collect();
    println!("  {} names, methods or types rust-analyzer could not resolve{}", unresolved.len(), at_places(&unresolved, show));
    println!(
        "  {} macro_rules! bodies name paths; their {} calls make uses this run cannot see{}",
        blind.macro_bodies.len(),
        blind.macro_calls.len(),
        named_places(&blind.macro_calls, show)
    );
    println!("  {} include!s of other files{}", blind.includes.len(), at_places(&blind.includes, show));
    println!(
        "  {} #[path] modules; a file that is a module of several crates is indexed for one only{}",
        blind.path_modules.len(),
        at_places(&blind.path_modules, show)
    );
    println!("  {} uses of items in modules of this crate that the index lacks{}", blind.undefined.len(), at_places(&blind.undefined, show));
    println!("  noted, not blind: {} calls through a trait point at the trait, not an impl;", blind.trait_calls);
    println!("    {} glob imports are resolved, and count only the names used", blind.glob_imports.len());
}

/// Each place with the name of what is there: `connect_db! at src/domain/order.rs:17`.
fn named_places(at: &[(Place, String)], show: usize) -> String {
    if at.is_empty() {
        return String::new();
    }
    let mut shown = at.iter().take(show).map(|(place, name)| format!("{name} at {place}")).collect::<Vec<_>>().join(", ");
    if at.len() > show {
        shown.push_str(", …");
    }
    format!(": {shown}")
}

fn at_places(at: &[Place], show: usize) -> String {
    if at.is_empty() {
        String::new()
    } else {
        format!(": {}", places(at, show))
    }
}
