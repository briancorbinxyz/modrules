//! Where the `#[cfg(test)]` code is. The diagnostics run turns `cfg(test)` off, so it reports each
//! `#[cfg(test)]` item inactive; a module declared there (`#[cfg(test)] mod tests;`) is test code
//! in its own file too, which that run never opens.

use crate::diagnostics::{Diagnostic, Gap};
use crate::index::{Index, Span};
use std::collections::HashSet;

pub type Regions = Vec<(String, Span)>;

pub fn regions(index: &Index, diagnostics: &[Diagnostic]) -> Regions {
    let mut regions: Regions = diagnostics
        .iter()
        .filter(|diagnostic| matches!(&diagnostic.gap, Gap::CfgOut(reason) if reason.contains("test is disabled")))
        .map(|diagnostic| (diagnostic.file.clone(), diagnostic.span))
        .collect();
    let mut test_modules: HashSet<&str> = HashSet::new();
    let mut texts = std::collections::HashMap::new();
    for reference in index.references.iter().filter(|reference| reference.to.is_module) {
        let inside = regions.iter().any(|(file, span)| *file == reference.file && span.contains(reference.pos));
        if !inside {
            continue;
        }
        let text = texts
            .entry(reference.file.as_str())
            .or_insert_with(|| std::fs::read_to_string(format!("{}/{}", index.root, reference.file)).unwrap_or_default());
        let line = text.lines().nth(reference.pos.line as usize).unwrap_or("");
        let before = line.get(..reference.pos.col as usize).unwrap_or("");
        if before.trim_end().ends_with("mod") {
            test_modules.insert(reference.symbol.as_str());
        }
    }
    // A test module's own files, and the files of every module inside it.
    let module_symbols: Vec<(String, &crate::index::ModuleDef)> = index
        .modules
        .iter()
        .flat_map(|(file, defs)| defs.iter().map(move |def| (file.clone(), def)))
        .collect();
    let prefixes: Vec<String> = test_modules.iter().map(|symbol| symbol.to_string()).collect();
    for (file, def) in module_symbols {
        let symbol = module_symbol(index, &file, def);
        if prefixes.iter().any(|prefix| symbol.as_deref().is_some_and(|own| own.starts_with(prefix.as_str()))) {
            regions.push((file, def.span));
        }
    }
    regions
}

/// The SCIP symbol a module definition was read from, found again by its position.
fn module_symbol(index: &Index, file: &str, def: &crate::index::ModuleDef) -> Option<String> {
    index.module_symbols.get(&(file.to_string(), def.span.start.line, def.span.start.col)).cloned()
}
