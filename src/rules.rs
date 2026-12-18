//! The rules file: ordered layers, and forbidden dependencies between modules or on outside paths.
//!
//! ```toml
//! package = "layered"         # which package's crate to check
//! target = "lib"              # "lib", or "bin rg", "test name" and so on
//! ignore = ["crate::tests"]   # modules whose own uses aren't checked
//! layers = ["crate::app", "crate::infra", "crate::domain"]   # outermost first
//!
//! [[forbid]]
//! from = "crate::domain"
//! to = "crate::infra"
//!
//! [[forbid]]                  # an outside path: another crate, or std
//! from = "crate::domain"
//! to = "std::process"
//! ```

use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rules {
    pub package: Option<String>,
    pub target: Option<String>,
    #[serde(default)]
    pub ignore: Vec<String>,
    #[serde(default)]
    pub layers: Vec<String>,
    #[serde(default)]
    pub forbid: Vec<Forbid>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Forbid {
    pub from: String,
    pub to: String,
    pub reason: Option<String>,
}

/// True when `path` is `prefix` or inside it.
pub fn within(path: &str, prefix: &str) -> bool {
    path == prefix || (path.starts_with(prefix) && path[prefix.len()..].starts_with("::"))
}

impl Rules {
    pub fn read(path: &std::path::Path) -> anyhow::Result<Rules> {
        Ok(toml::from_str(&std::fs::read_to_string(path)?)?)
    }

    pub fn ignored(&self, module: &str) -> bool {
        self.ignore.iter().any(|prefix| within(module, prefix))
    }

    /// The position of the module's layer, outermost 0, by the longest layer that contains it.
    fn layer(&self, module: &str) -> Option<usize> {
        self.layers
            .iter()
            .enumerate()
            .filter(|(_, prefix)| within(module, prefix))
            .max_by_key(|(_, prefix)| prefix.len())
            .map(|(position, _)| position)
    }

    /// Why a use from `from` of `to` breaks a rule, or `None` when it doesn't.
    pub fn broken(&self, from: &str, to: &str) -> Option<String> {
        if self.ignored(from) {
            return None;
        }
        if let (Some(from_layer), Some(to_layer)) = (self.layer(from), self.layer(to)) {
            if to_layer < from_layer {
                return Some(format!(
                    "layer {} may not use layer {}, which is above it",
                    self.layers[from_layer], self.layers[to_layer]
                ));
            }
        }
        self.forbid.iter().find(|rule| within(from, &rule.from) && within(to, &rule.to)).map(|rule| {
            let reason = rule.reason.as_deref().map(|why| format!(": {why}")).unwrap_or_default();
            format!("{} may not use {}{reason}", rule.from, rule.to)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Rules {
        toml::from_str(
            r#"
            layers = ["crate::app", "crate::infra", "crate::domain"]
            [[forbid]]
            from = "crate::domain"
            to = "std::process"
            "#,
        )
        .unwrap()
    }

    #[test]
    fn an_inner_layer_may_not_use_an_outer_one() {
        assert!(rules().broken("crate::domain::order", "crate::infra::db").is_some());
        assert!(rules().broken("crate::infra::db", "crate::domain").is_none());
    }

    #[test]
    fn a_forbidden_outside_path_breaks_a_rule() {
        assert!(rules().broken("crate::domain", "std::process::Command").is_some());
        assert!(rules().broken("crate::domain", "std::processor").is_none());
    }
}
