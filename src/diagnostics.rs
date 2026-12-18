//! rust-analyzer's own diagnostics, read for what they say about what it could not analyse.

use crate::index::{Pos, Span};
use regex::Regex;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Gap {
    /// Code behind a `#[cfg]` that is off in this configuration; the reason names the cfg.
    CfgOut(String),
    /// A macro or proc-macro call rust-analyzer could not expand.
    NotExpanded(String),
    /// A name, import, method or field rust-analyzer could not resolve, or a type it could not infer.
    Unresolved(String),
}

#[derive(Clone, Debug)]
pub struct Diagnostic {
    pub file: String,
    pub span: Span,
    pub gap: Gap,
}

const NOT_EXPANDED: &[&str] =
    &["unresolved-macro-call", "unresolved-proc-macro", "macro-error", "macro-def-error", "proc-macro-disabled"];
const UNRESOLVED: &[&str] = &[
    "E0432", "E0433", "E0425", "E0412", "E0599", "E0609", "E0282", "unresolved-module",
    "unresolved-extern-crate", "unresolved-import", "unresolved-method-call", "unresolved-field",
    "unresolved-assoc-item", "unresolved-ident",
];

pub fn parse(text: &str, root: &str) -> Vec<Diagnostic> {
    let line = Regex::new(
        r#"^at crate (?<krate>[^,]+), file (?<file>.+?): (?<severity>\w+) \w+\("(?<code>[^"]+)"[^)]*\) from LineCol \{ line: (?<l1>\d+), col: (?<c1>\d+) \} to LineCol \{ line: (?<l2>\d+), col: (?<c2>\d+) \}: (?<message>.*)$"#,
    )
    .expect("the diagnostic pattern compiles");
    let prefix = format!("{}/", root.trim_end_matches('/'));
    let mut found = Vec::new();
    for text_line in text.lines() {
        let Some(groups) = line.captures(text_line) else { continue };
        let code = &groups["code"];
        let message = groups["message"].to_string();
        let gap = if code == "inactive_code" {
            let reason = message.rsplit("directives: ").next().unwrap_or("").to_string();
            Gap::CfgOut(reason)
        } else if NOT_EXPANDED.contains(&code) {
            Gap::NotExpanded(message)
        } else if UNRESOLVED.contains(&code) {
            Gap::Unresolved(message)
        } else {
            continue;
        };
        let number = |name: &str| groups[name].parse::<i32>().unwrap_or(0);
        let span = Span {
            start: Pos { line: number("l1"), col: number("c1") },
            end: Pos { line: number("l2"), col: number("c2") },
        };
        let file = groups["file"].strip_prefix(&prefix).unwrap_or(&groups["file"]).to_string();
        found.push(Diagnostic { file, span, gap });
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_inactive_region_and_its_cfg() {
        let text = r#"at crate layered, file /p/src/domain/order.rs: WeakWarning RaLint("inactive_code", WeakWarning) from LineCol { line: 18, col: 0 } to LineCol { line: 22, col: 1 }: code is inactive due to #[cfg] directives: feature = "fast" is disabled"#;
        let found = parse(text, "/p");
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].file, "src/domain/order.rs");
        assert_eq!(found[0].gap, Gap::CfgOut("feature = \"fast\" is disabled".into()));
    }
}
