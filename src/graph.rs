//! The module graph of one crate target, and its strongly connected components.

use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};

/// Where an edge was seen: the file and line of a use, and the item it named.
#[derive(Clone, Debug)]
pub struct Evidence {
    pub file: String,
    pub line: i32,
    pub item: String,
    /// The use sits in code that is `#[cfg]`'d out; rust-analyzer resolved its path by name only.
    pub cfg_out: bool,
}

pub type Module = String;

#[derive(Default)]
pub struct Graph {
    pub modules: BTreeSet<Module>,
    pub edges: BTreeMap<(Module, Module), Vec<Evidence>>,
}

impl Graph {
    pub fn add_module(&mut self, module: &str) {
        self.modules.insert(module.to_string());
    }

    pub fn add_edge(&mut self, from: &str, to: &str, evidence: Evidence) {
        self.add_module(from);
        self.add_module(to);
        self.edges.entry((from.to_string(), to.to_string())).or_default().push(evidence);
    }

    fn successors(&self, keep: &dyn Fn(&str, &str) -> bool) -> HashMap<&str, Vec<&str>> {
        let mut next: HashMap<&str, Vec<&str>> = HashMap::new();
        for (from, to) in self.edges.keys() {
            if keep(from, to) {
                next.entry(from.as_str()).or_default().push(to.as_str());
            }
        }
        next
    }

    /// Strongly connected components with more than one module, over the edges `keep` accepts.
    pub fn cycles(&self, keep: &dyn Fn(&str, &str) -> bool) -> Vec<Vec<Module>> {
        let next = self.successors(keep);
        let mut tarjan = Tarjan::new(&next);
        for module in &self.modules {
            if !tarjan.index.contains_key(module.as_str()) {
                tarjan.visit(module);
            }
        }
        tarjan.components.retain(|component| component.len() > 1);
        tarjan.components.sort_by_key(|component| std::cmp::Reverse(component.len()));
        tarjan.components
    }

    /// One shortest cycle through the first module of a component, staying inside it.
    pub fn shortest_cycle(&self, component: &[Module], keep: &dyn Fn(&str, &str) -> bool) -> Vec<Module> {
        let members: BTreeSet<&str> = component.iter().map(String::as_str).collect();
        let next = self.successors(&|from, to| keep(from, to) && members.contains(from) && members.contains(to));
        let start = members.iter().next().copied().unwrap_or_default();
        let mut came_from: HashMap<&str, &str> = HashMap::new();
        let mut queue = VecDeque::from([start]);
        while let Some(at) = queue.pop_front() {
            for &to in next.get(at).into_iter().flatten() {
                if to == start {
                    let mut path = vec![at.to_string()];
                    let mut back = at;
                    while back != start {
                        back = came_from[back];
                        path.push(back.to_string());
                    }
                    path.reverse();
                    return path;
                }
                if !came_from.contains_key(to) {
                    came_from.insert(to, at);
                    queue.push_back(to);
                }
            }
        }
        Vec::new()
    }
}

/// True when one module is the other's ancestor: `crate::a` and `crate::a::b`.
pub fn parent_child(from: &str, to: &str) -> bool {
    let nested = |outer: &str, inner: &str| inner.starts_with(outer) && inner[outer.len()..].starts_with("::");
    nested(from, to) || nested(to, from)
}

struct Tarjan<'a> {
    next: &'a HashMap<&'a str, Vec<&'a str>>,
    index: HashMap<&'a str, usize>,
    low: HashMap<&'a str, usize>,
    stack: Vec<&'a str>,
    on_stack: BTreeSet<&'a str>,
    components: Vec<Vec<Module>>,
}

impl<'a> Tarjan<'a> {
    fn new(next: &'a HashMap<&'a str, Vec<&'a str>>) -> Self {
        Tarjan {
            next,
            index: HashMap::new(),
            low: HashMap::new(),
            stack: Vec::new(),
            on_stack: BTreeSet::new(),
            components: Vec::new(),
        }
    }

    fn visit(&mut self, module: &'a str) {
        let order = self.index.len();
        self.index.insert(module, order);
        self.low.insert(module, order);
        self.stack.push(module);
        self.on_stack.insert(module);
        for &to in self.next.get(module).into_iter().flatten() {
            if !self.index.contains_key(to) {
                self.visit(to);
                let low = self.low[module].min(self.low[to]);
                self.low.insert(module, low);
            } else if self.on_stack.contains(to) {
                let low = self.low[module].min(self.index[to]);
                self.low.insert(module, low);
            }
        }
        if self.low[module] == self.index[module] {
            let mut component = Vec::new();
            while let Some(member) = self.stack.pop() {
                self.on_stack.remove(member);
                component.push(member.to_string());
                if member == module {
                    break;
                }
            }
            component.sort();
            self.components.push(component);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn evidence() -> Evidence {
        Evidence { file: "f.rs".into(), line: 0, item: "x".into(), cfg_out: false }
    }

    #[test]
    fn finds_a_two_module_cycle_and_its_path() {
        let mut graph = Graph::default();
        graph.add_edge("crate::a", "crate::b", evidence());
        graph.add_edge("crate::b", "crate::a", evidence());
        graph.add_edge("crate::b", "crate::c", evidence());
        let all = |_: &str, _: &str| true;
        let cycles = graph.cycles(&all);
        assert_eq!(cycles, vec![vec!["crate::a".to_string(), "crate::b".to_string()]]);
        assert_eq!(graph.shortest_cycle(&cycles[0], &all), vec!["crate::a", "crate::b"]);
    }

    #[test]
    fn parent_and_child_are_nested_but_siblings_are_not() {
        assert!(parent_child("crate::a", "crate::a::b"));
        assert!(!parent_child("crate::a", "crate::ab"));
    }
}
