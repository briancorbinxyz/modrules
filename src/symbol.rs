//! What a SCIP symbol from rust-analyzer names: which crate target, which module, which item.
//!
//! rust-analyzer writes `rust-analyzer cargo <package> <version> <descriptors>`, where the first
//! descriptors are the target: `lib/`, `bin/<name>/`, `test/<name>/`, `example/<name>/`,
//! `bench/<name>/` or `custom-build/`. Every namespace descriptor after that is a module.

use scip::types::descriptor::Suffix;

/// A crate target: a package and which of its compilation targets.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Target {
    pub package: String,
    pub kind: String,
    pub name: String,
}

impl Target {
    pub fn label(&self) -> String {
        if self.kind == "lib" || self.kind == "custom-build" {
            format!("{} ({})", self.package, self.kind)
        } else {
            format!("{} ({} {})", self.package, self.kind, self.name)
        }
    }
}

/// A global symbol, split into its target, its module path and whether it names a module itself.
#[derive(Clone, Debug)]
pub struct Named {
    pub target: Target,
    /// Module path below the crate root, e.g. `["flags", "defs"]`.
    pub module: Vec<String>,
    /// True when the symbol is the module itself rather than an item in it.
    pub is_module: bool,
    /// The item path inside the module, for printing (`Flag#name()`).
    pub item: String,
}

pub fn parse(symbol: &str) -> Option<Named> {
    if scip::symbol::is_local_symbol(symbol) {
        return None;
    }
    let parsed = scip::symbol::parse_symbol(symbol).ok()?;
    let package = parsed.package.as_ref()?;
    let descriptors = &parsed.descriptors;
    let kind = descriptors.first()?.name.clone();
    let (name, skip) = match kind.as_str() {
        "lib" | "custom-build" => (String::new(), 1),
        _ => (descriptors.get(1)?.name.clone(), 2),
    };
    let mut module = Vec::new();
    let mut rest = descriptors.iter().skip(skip).peekable();
    while let Some(descriptor) = rest.peek() {
        if descriptor.suffix.enum_value_or_default() != Suffix::Namespace {
            break;
        }
        module.push(descriptor.name.clone());
        rest.next();
    }
    // `impl#[Db][Repository]save().` names `Db::save`: the impl's first type parameter is its
    // self type, any second its trait.
    let mut item: Vec<String> = Vec::new();
    let mut in_impl = 0;
    for descriptor in rest {
        let suffix = descriptor.suffix.enum_value_or_default();
        if descriptor.name == "impl" && suffix == Suffix::Type {
            in_impl = 1;
        } else if in_impl > 0 && suffix == Suffix::TypeParameter {
            if in_impl == 1 {
                item.push(descriptor.name.clone());
            }
            in_impl += 1;
        } else {
            in_impl = 0;
            item.push(descriptor.name.clone());
        }
    }
    Some(Named {
        target: Target { package: package.name.clone(), kind, name },
        module,
        is_module: item.is_empty(),
        item: item.join("::"),
    })
}

pub fn module_path(module: &[String]) -> String {
    if module.is_empty() {
        "crate".to_string()
    } else {
        format!("crate::{}", module.join("::"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_a_bin_target_module_and_item() {
        let named = parse("rust-analyzer cargo ripgrep 16.0.0 bin/rg/flags/Flag#name_short().").unwrap();
        assert_eq!(named.target.kind, "bin");
        assert_eq!(named.target.name, "rg");
        assert_eq!(module_path(&named.module), "crate::flags");
        assert!(!named.is_module);
    }

    #[test]
    fn a_module_symbol_is_a_module() {
        let named = parse("rust-analyzer cargo layered 0.1.0 lib/domain/order/").unwrap();
        assert!(named.is_module);
        assert_eq!(module_path(&named.module), "crate::domain::order");
    }

    #[test]
    fn an_impl_method_is_named_by_its_self_type() {
        let named = parse("rust-analyzer cargo layered 0.1.0 lib/infra/db/impl#[Db][Repository]save().").unwrap();
        assert_eq!(named.item, "Db::save");
    }

    #[test]
    fn locals_are_not_named() {
        assert!(parse("local 3").is_none());
    }
}
