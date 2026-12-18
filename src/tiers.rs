//! Test tiers as a reachability rule on resolved names: a unit test reaches nothing banned (a
//! process, a connection, a sleep), and an end-to-end test does. The same rule as the Tastic
//! repos' `cargo xtask tiers`, with rust-analyzer resolving the calls instead of a syn walk.

use crate::index::{FunctionDef, Index, Pos};
use crate::symbol::{self, Named};
use regex::Regex;
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TierRules {
    /// Paths a unit test may not reach, by leading segments, each with why.
    pub banned: BTreeMap<String, String>,
    /// The workspace's own functions that make a test an integration test, by path.
    #[serde(default)]
    pub helpers: BTreeMap<String, String>,
    /// Functions whose own banned calls a unit test is let off, each with why.
    #[serde(default)]
    pub reviewed: BTreeMap<String, String>,
    /// Test targets of the end-to-end tier besides `tests/e2e`, as `package::target`.
    #[serde(default)]
    pub e2e_targets: Vec<String>,
    /// Where a call through a trait goes: to every impl of it in the workspace, by name ("all", the
    /// default), to those in `#[cfg(test)]` code, the fakes ("test-impls"), or nowhere ("none").
    #[serde(default = "all")]
    pub follow_traits: String,
    /// Packages left out, each with why.
    #[serde(default)]
    pub skip_packages: BTreeMap<String, String>,
}

fn all() -> String {
    "all".to_string()
}

/// The path a person writes for a symbol: `std::process::Command::new`, `proptastic::stuck::stuck_after`.
fn path_of(named: &Named) -> String {
    let mut parts = vec![named.target.package.replace('-', "_")];
    parts.extend(named.module.iter().cloned());
    if !named.item.is_empty() {
        parts.push(named.item.clone());
    }
    parts.join("::")
}

fn within(path: &str, prefix: &str) -> bool {
    path == prefix || (path.starts_with(prefix) && path[prefix.len()..].starts_with("::"))
}

struct Test<'a> {
    def: &'a FunctionDef,
    file: &'a str,
    named: Named,
    e2e: bool,
    paused_clock: bool,
}

pub struct Calls<'a> {
    /// Each function's uses: the symbol and the line.
    out: HashMap<&'a str, Vec<(&'a str, i32)>>,
    defined: HashMap<&'a str, (&'a str, &'a FunctionDef)>,
    /// Trait method `(trait, method)` to the workspace's impls of it, by name.
    impls: HashMap<(String, String), Vec<&'a str>>,
    /// Every impl method of a trait, with its self type's name, for the `mentioned` policy.
    all_impls: HashMap<(String, String), Vec<(String, &'a str)>>,
}

fn calls<'a>(index: &'a Index, rules: &TierRules, test_code: &[(String, crate::index::Span)]) -> Calls<'a> {
    let impl_method = Regex::new(r"impl#\[`?(?<self_type>[A-Za-z0-9_]+)[^\]]*\]\[`?(?<trait>[A-Za-z0-9_]+)[^\]]*\](?<method>[A-Za-z0-9_]+)\(\)\.$").expect("compiles");
    let mut calls = Calls { out: HashMap::new(), defined: HashMap::new(), impls: HashMap::new(), all_impls: HashMap::new() };
    for (file, defs) in &index.functions {
        for def in defs {
            calls.defined.insert(def.symbol.as_str(), (file.as_str(), def));
            let fake = test_code.iter().any(|(in_file, span)| in_file == file && span.contains(def.name));
            if let Some(found) = impl_method.captures(&def.symbol) {
                let key = (found["trait"].to_string(), found["method"].to_string());
                calls.all_impls.entry(key).or_default().push((found["self_type"].to_string(), def.symbol.as_str()));
            }
            let followed = match rules.follow_traits.as_str() {
                "none" | "mentioned" => false,
                "test-impls" => fake,
                _ => true,
            };
            if let Some(found) = impl_method.captures(&def.symbol).filter(|_| followed) {
                calls.impls.entry((found["trait"].to_string(), found["method"].to_string())).or_default().push(def.symbol.as_str());
            }
        }
    }
    for reference in &index.references {
        if let Some(caller) = index.function_at(&reference.file, reference.pos) {
            calls.out.entry(caller.symbol.as_str()).or_default().push((reference.symbol.as_str(), reference.pos.line));
        }
    }
    calls
}

/// The trait and method a call names, when it names a trait's method rather than an impl's.
fn trait_method(index: &Index, symbol: &str) -> Option<(String, String)> {
    let hash = symbol.rfind('#')?;
    let owner = &symbol[..=hash];
    if owner.contains("impl#") || !matches!(index.kinds.get(owner), Some(scip::types::symbol_information::Kind::Trait)) {
        return None;
    }
    let trait_name = owner[..hash].rsplit('/').next()?.trim_matches('`').to_string();
    let method = symbol[hash + 1..].trim_end_matches("().").to_string();
    Some((trait_name, method))
}

pub struct Report {
    pub unit: usize,
    pub e2e: usize,
    pub ignored: usize,
    pub unit_reaching: Vec<String>,
    pub e2e_not_reaching: Vec<String>,
    pub trait_expansions: usize,
}

pub fn check(index: &Index, rules: &TierRules, test_code: &[(String, crate::index::Span)]) -> Report {
    let calls = calls(index, rules, test_code);
    let tests = tests(index, rules);
    let mut report = Report { unit: 0, e2e: 0, ignored: 0, unit_reaching: Vec::new(), e2e_not_reaching: Vec::new(), trait_expansions: 0 };
    let banned_all = Reach::new(index, &calls, rules, false, true, &mut report);
    let banned_unpaused = Reach::new(index, &calls, rules, true, true, &mut report);
    let banned_for_e2e = Reach::new(index, &calls, rules, false, false, &mut report);
    for (test, ignored) in &tests {
        if *ignored {
            report.ignored += 1;
            continue;
        }
        if rules.follow_traits == "mentioned" {
            let way = forward(index, &calls, rules, test, &mut report);
            let name = format!("{} ({}:{})", path_of(&test.named), test.file, test.def.name.line + 1);
            match (test.e2e, way) {
                (true, None) => report.e2e_not_reaching.push(name),
                (false, Some(way)) => report.unit_reaching.push(format!("{name}\n      {way}")),
                _ => {}
            }
            if test.e2e {
                report.e2e += 1;
            } else {
                report.unit += 1;
            }
            continue;
        }
        let reach = if test.e2e {
            &banned_for_e2e
        } else if test.paused_clock {
            &banned_unpaused
        } else {
            &banned_all
        };
        let way = reach.way(test.def.symbol.as_str());
        let name = format!("{} ({}:{})", path_of(&test.named), test.file, test.def.name.line + 1);
        if test.e2e {
            report.e2e += 1;
            if way.is_none() {
                report.e2e_not_reaching.push(name);
            }
        } else {
            report.unit += 1;
            if let Some(way) = way {
                report.unit_reaching.push(format!("{name}\n      {way}"));
            }
        }
    }
    report
}

/// The type a symbol belongs to, by name: `Slow` for `…/Slow#draw().` or `…/impl#[Slow][Source]draw().`.
fn type_of(symbol: &str) -> Option<&str> {
    if let Some(start) = symbol.find("impl#[") {
        let rest = &symbol[start + 6..];
        return rest.split(']').next().map(|name| name.trim_matches('`').split('<').next().unwrap_or(name));
    }
    let hash = symbol.rfind('#')?;
    symbol[..hash].rsplit('/').next().map(|name| name.trim_matches('`'))
}

/// Searches forward from one test: a trait call goes into an impl only once the code reached so
/// far names that impl's self type, as a test that hands in a fake names the fake.
fn forward(index: &Index, calls: &Calls<'_>, rules: &TierRules, test: &Test<'_>, report: &mut Report) -> Option<String> {
    let mut came_from: HashMap<&str, &str> = HashMap::new();
    let mut seen: HashSet<&str> = HashSet::from([test.def.symbol.as_str()]);
    let mut queue: VecDeque<&str> = VecDeque::from([test.def.symbol.as_str()]);
    let mut mentioned: HashSet<&str> = HashSet::new();
    let mut pending: Vec<((String, String), &str)> = Vec::new();
    loop {
        while let Some(at) = queue.pop_front() {
            let reviewed = !test.e2e && symbol::parse(at).is_some_and(|named| rules.reviewed.contains_key(&path_of(&named)));
            for &(callee, _) in calls.out.get(at).into_iter().flatten() {
                if let Some(named) = symbol::parse(callee) {
                    let path = path_of(&named);
                    let banned = rules
                        .banned
                        .iter()
                        .find(|(prefix, _)| crate::rules::names(&path, prefix) && !(test.paused_clock && prefix.starts_with("tokio::time")))
                        .or_else(|| rules.helpers.iter().find(|(helper, _)| within(&path, helper)));
                    if let (Some((_, why)), false) = (banned, reviewed) {
                        let mut steps = vec![format!("{path}: {why}")];
                        let mut back = at;
                        while let Some(&before) = came_from.get(back) {
                            steps.push(symbol::parse(back).map(|named| path_of(&named)).unwrap_or_default());
                            back = before;
                        }
                        steps.reverse();
                        return Some(steps.join(" -> "));
                    }
                }
                if let Some(name) = type_of(callee) {
                    mentioned.insert(name);
                }
                if let Some(key) = trait_method(index, callee) {
                    pending.push((key, at));
                }
                if calls.defined.contains_key(callee) && seen.insert(callee) {
                    came_from.insert(callee, at);
                    queue.push_back(callee);
                }
            }
        }
        let mut grew = false;
        for (key, caller) in &pending {
            for (self_type, implementation) in calls.all_impls.get(key).into_iter().flatten() {
                if mentioned.contains(self_type.as_str()) && seen.insert(implementation) {
                    report.trait_expansions += 3;
                    came_from.insert(implementation, caller);
                    queue.push_back(implementation);
                    grew = true;
                }
            }
        }
        if !grew {
            return None;
        }
    }
}

/// For each function, the next step on a shortest way to a banned use, found backwards from them.
struct Reach<'a> {
    next: HashMap<&'a str, Step<'a>>,
}

enum Step<'a> {
    Banned(String, String),
    Call(&'a str),
}

impl<'a> Reach<'a> {
    fn new(index: &'a Index, calls: &Calls<'a>, rules: &TierRules, paused: bool, let_off: bool, report: &mut Report) -> Reach<'a> {
        let mut next: HashMap<&'a str, Step<'a>> = HashMap::new();
        let mut callers: HashMap<&'a str, Vec<&'a str>> = HashMap::new();
        let mut queue = VecDeque::new();
        for (&caller, uses) in &calls.out {
            let reviewed = let_off && symbol::parse(caller).is_some_and(|named| rules.reviewed.contains_key(&path_of(&named)));
            for &(callee, _) in uses {
                let Some(named) = symbol::parse(callee) else { continue };
                let path = path_of(&named);
                let why = rules
                    .banned
                    .iter()
                    .find(|(prefix, _)| crate::rules::names(&path, prefix) && !(paused && prefix.starts_with("tokio::time")))
                    .or_else(|| rules.helpers.iter().find(|(helper, _)| within(&path, helper)));
                if let Some((_, why)) = why {
                    if !reviewed && !next.contains_key(caller) {
                        next.insert(caller, Step::Banned(path, why.clone()));
                        queue.push_back(caller);
                    }
                }
                callers.entry(callee).or_default().push(caller);
                if let Some(key) = trait_method(index, callee) {
                    for &implementation in calls.impls.get(&key).into_iter().flatten() {
                        report.trait_expansions += 1;
                        callers.entry(implementation).or_default().push(caller);
                    }
                }
            }
        }
        while let Some(at) = queue.pop_front() {
            for &caller in callers.get(at).into_iter().flatten() {
                if !next.contains_key(caller) && calls.defined.contains_key(caller) {
                    next.insert(caller, Step::Call(at));
                    queue.push_back(caller);
                }
            }
        }
        Reach { next }
    }

    fn way(&self, from: &str) -> Option<String> {
        let mut steps = Vec::new();
        let mut at = from;
        let mut seen = HashSet::new();
        loop {
            match self.next.get(at)? {
                Step::Banned(path, why) => {
                    steps.push(format!("{path}: {why}"));
                    return Some(steps.join(" -> "));
                }
                Step::Call(callee) => {
                    if !seen.insert(*callee) {
                        return None;
                    }
                    let shown = symbol::parse(callee).map(|named| path_of(&named)).unwrap_or_else(|| callee.to_string());
                    steps.push(shown);
                    at = callee;
                }
            }
        }
    }
}

fn tests<'a>(index: &'a Index, rules: &TierRules) -> Vec<(Test<'a>, bool)> {
    let attribute = Regex::new(r"#\[\s*(?<kind>test|tokio::test|proptastic::property|property)\b(?<args>[^\]]*)\]").expect("compiles");
    let mut found = Vec::new();
    for (file, defs) in &index.functions {
        let text = std::fs::read_to_string(format!("{}/{file}", index.root)).unwrap_or_default();
        let lines: Vec<&str> = text.lines().collect();
        for def in defs {
            let head = head_of(&lines, def.span.start, def.name);
            let Some(attr) = attribute.captures(&head) else { continue };
            let Some(named) = symbol::parse(&def.symbol) else { continue };
            if rules.skip_packages.contains_key(&named.target.package) {
                continue;
            }
            let target = format!("{}::{}", named.target.package.replace('-', "_"), named.target.name);
            let e2e = (named.target.kind == "test" && named.target.name == "e2e")
                || named.module.iter().any(|segment| segment == "e2e")
                || rules.e2e_targets.contains(&target);
            let paused_clock = attr["args"].contains("start_paused = true");
            let ignored = head.contains("#[ignore");
            found.push((Test { def, file: file.as_str(), named, e2e, paused_clock }, ignored));
        }
    }
    found
}

/// A function's text from its first attribute to its name: where its attributes are.
fn head_of(lines: &[&str], start: Pos, name: Pos) -> String {
    let first = start.line.max(0) as usize;
    let last = (name.line.max(0) as usize).min(lines.len().saturating_sub(1));
    lines.get(first..=last).map(|slice| slice.join("\n")).unwrap_or_default()
}

pub fn print(report: &Report, show: usize) -> usize {
    println!(
        "tiers: {} unit tests, {} end-to-end tests, {} ignored and in neither",
        report.unit, report.e2e, report.ignored
    );
    println!("unit tests that reach something banned: {}", report.unit_reaching.len());
    for line in report.unit_reaching.iter().take(show * 3) {
        println!("  {line}");
    }
    println!("end-to-end tests that reach nothing banned: {}", report.e2e_not_reaching.len());
    for line in report.e2e_not_reaching.iter().take(show * 3) {
        println!("  {line}");
    }
    println!("blind spots: calls through a trait were followed to impls by name ({} such steps);", report.trait_expansions / 3);
    println!("  calls made inside local macro_rules! bodies are not followed (see the module report)");
    report.unit_reaching.len() + report.e2e_not_reaching.len()
}
