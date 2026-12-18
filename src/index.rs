//! Reads rust-analyzer's SCIP index into modules, references and macro definitions.

use crate::symbol::{self, Named, Target};
use protobuf::Message;
use scip::types::symbol_information::Kind;
use std::collections::HashMap;
use std::path::Path;

/// A position, zero-based as SCIP and rust-analyzer give it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub line: i32,
    pub col: i32,
}

#[derive(Clone, Copy, Debug)]
pub struct Span {
    pub start: Pos,
    pub end: Pos,
}

impl Span {
    pub fn from_scip(range: &[i32]) -> Option<Span> {
        match range {
            [line, start, end] => Some(Span {
                start: Pos { line: *line, col: *start },
                end: Pos { line: *line, col: *end },
            }),
            [start_line, start, end_line, end] => Some(Span {
                start: Pos { line: *start_line, col: *start },
                end: Pos { line: *end_line, col: *end },
            }),
            _ => None,
        }
    }

    pub fn contains(&self, pos: Pos) -> bool {
        self.start <= pos && pos <= self.end
    }

    fn size(&self) -> (i32, i32) {
        (self.end.line - self.start.line, self.end.col - self.start.col)
    }
}

/// A module as defined in a file: the whole file, or an inline `mod name { … }` inside it.
#[derive(Clone, Debug)]
pub struct ModuleDef {
    pub target: Target,
    pub module: Vec<String>,
    pub span: Span,
}

/// A use of a global symbol, outside its own definition.
#[derive(Clone, Debug)]
pub struct Reference {
    pub file: String,
    pub pos: Pos,
    pub symbol: String,
    pub to: Named,
}

/// A `macro_rules!` defined in the project: where it is, so its body can be read.
#[derive(Clone, Debug)]
pub struct MacroDef {
    pub symbol: String,
    pub file: String,
    pub span: Span,
}

/// A function or method as defined: its symbol, its whole extent with attributes, and its name.
#[derive(Clone, Debug)]
pub struct FunctionDef {
    pub symbol: String,
    pub span: Span,
    pub name: Pos,
}

pub struct Index {
    /// Every global symbol the index has a definition for.
    pub defined: std::collections::HashSet<String>,
    /// Each module definition's own symbol, by file and the start of its extent.
    pub module_symbols: HashMap<(String, i32, i32), String>,
    pub functions: HashMap<String, Vec<FunctionDef>>,
    pub root: String,
    pub modules: HashMap<String, Vec<ModuleDef>>,
    pub references: Vec<Reference>,
    pub macros: Vec<MacroDef>,
    pub kinds: HashMap<String, Kind>,
    /// Every definition site, by file, to tell analysed code from code rust-analyzer skipped.
    pub definitions: HashMap<String, Vec<Pos>>,
}

const DEFINITION: i32 = 1;

pub fn read(path: &Path) -> anyhow::Result<Index> {
    let bytes = std::fs::read(path)?;
    let index = scip::types::Index::parse_from_bytes(&bytes)?;
    let mut out = Index {
        root: index.metadata.project_root.trim_start_matches("file://").to_string(),
        defined: std::collections::HashSet::new(),
        module_symbols: HashMap::new(),
        functions: HashMap::new(),
        modules: HashMap::new(),
        references: Vec::new(),
        macros: Vec::new(),
        kinds: HashMap::new(),
        definitions: HashMap::new(),
    };
    for info in &index.external_symbols {
        out.kinds.insert(info.symbol.clone(), info.kind.enum_value_or_default());
    }
    for document in &index.documents {
        read_document(document, &mut out);
    }
    Ok(out)
}

fn read_document(document: &scip::types::Document, out: &mut Index) {
    let file = document.relative_path.clone();
    for info in &document.symbols {
        out.kinds.insert(info.symbol.clone(), info.kind.enum_value_or_default());
    }
    for occurrence in &document.occurrences {
        let Some(span) = Span::from_scip(&occurrence.range) else { continue };
        let Some(named) = symbol::parse(&occurrence.symbol) else { continue };
        if occurrence.symbol_roles & DEFINITION != 0 {
            out.defined.insert(occurrence.symbol.clone());
            out.definitions.entry(file.clone()).or_default().push(span.start);
            let whole = Span::from_scip(&occurrence.enclosing_range).unwrap_or(span);
            if named.is_module {
                out.module_symbols.insert((file.clone(), whole.start.line, whole.start.col), occurrence.symbol.clone());
                let def = ModuleDef { target: named.target, module: named.module, span: whole };
                out.modules.entry(file.clone()).or_default().push(def);
            } else if occurrence.symbol.ends_with(").") {
                let def = FunctionDef { symbol: occurrence.symbol.clone(), span: whole, name: span.start };
                out.functions.entry(file.clone()).or_default().push(def);
            } else if occurrence.symbol.ends_with('!') {
                let def = MacroDef { symbol: occurrence.symbol.clone(), file: file.clone(), span: whole };
                out.macros.push(def);
            }
        } else {
            let reference = Reference { file: file.clone(), pos: span.start, symbol: occurrence.symbol.clone(), to: named };
            out.references.push(reference);
        }
    }
}

impl Index {
    /// The innermost function that contains a position in a file.
    pub fn function_at(&self, file: &str, pos: Pos) -> Option<&FunctionDef> {
        let defs = self.functions.get(file)?;
        defs.iter().filter(|def| def.span.contains(pos) && def.name != pos).min_by_key(|def| def.span.size())
    }

    /// The innermost module that contains a position in a file.
    pub fn module_at(&self, file: &str, pos: Pos, prefer: Option<&Target>) -> Option<&ModuleDef> {
        let defs = self.modules.get(file)?;
        defs.iter()
            .filter(|def| def.span.contains(pos))
            .min_by_key(|def| (def.span.size(), prefer.is_some_and(|target| *target != def.target)))
    }
}
