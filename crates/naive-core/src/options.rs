//! Choices a backend offers for a session, such as a model or a permission
//! level. Only the backend knows what they mean.
use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

/// Chosen values by option ID.
pub type Settings = BTreeMap<String, String>;

/// Resolved configuration for one provider. Track wildcard choices separately
/// so missing options can skip the warning without changing submission.
#[derive(Clone, Default)]
pub struct OptionDefaults {
    pub values: Settings,
    pub inherited: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionSpec {
    pub id: String,
    pub name: String,
    pub default: String,
    /// Pass unsupported values through to the backend for validation.
    #[serde(default)]
    pub strict: bool,
    pub choices: Vec<OptionChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OptionChoice {
    pub id: String,
    pub label: String,
    pub detail: String,
    /// Options that exist only with this choice, like a model's reasoning levels.
    pub options: Vec<OptionSpec>,
}

impl OptionSpec {
    fn choice(&self, id: Option<&String>) -> Option<&OptionChoice> {
        self.choices.iter().find(|c| Some(&c.id) == id)
    }

    fn offers(&self, id: &str) -> bool {
        self.id == id || self.choices.iter().any(|c| offers(&c.options, id))
    }

    fn accepts(&self, id: &str, value: &str) -> bool {
        self.choices
            .iter()
            .any(|c| (self.id == id && c.id == value) || accepts(&c.options, id, value))
    }
}

/// Whether some combination of choices has this option.
pub fn offers(specs: &[OptionSpec], id: &str) -> bool {
    specs.iter().any(|spec| spec.offers(id))
}

/// Whether some combination of choices makes this value available.
pub fn accepts(specs: &[OptionSpec], id: &str, value: &str) -> bool {
    specs.iter().any(|spec| spec.accepts(id, value))
}

/// Select one choice per option. The first layer with a valid value wins, then
/// the backend's default. A value that another model does not support is skipped
/// here but stays in its layer, so returning to the first model restores it.
pub fn resolve<'a>(
    specs: &'a [OptionSpec],
    layers: &[&Settings],
) -> Vec<(&'a OptionSpec, &'a OptionChoice)> {
    let mut result = Vec::new();
    for spec in specs {
        let Some(choice) = layers
            .iter()
            .find_map(|layer| spec.choice(layer.get(&spec.id)))
            .or_else(|| spec.choice(Some(&spec.default)))
            .or_else(|| spec.choices.first())
        else {
            continue;
        };
        result.push((spec, choice));
        result.extend(resolve(&choice.options, layers));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(id: &str, default: &str, choices: Vec<OptionChoice>) -> OptionSpec {
        OptionSpec {
            id: id.into(),
            name: id.into(),
            default: default.into(),
            strict: false,
            choices,
        }
    }

    fn choice(id: &str, options: Vec<OptionSpec>) -> OptionChoice {
        OptionChoice {
            id: id.into(),
            label: id.into(),
            detail: String::new(),
            options,
        }
    }

    #[test]
    fn nested_choices_follow_their_parent_and_layers_apply_in_order() {
        let effort = |default, levels: &[&str]| {
            vec![spec(
                "effort",
                default,
                levels.iter().map(|id| choice(id, vec![])).collect(),
            )]
        };
        let specs = [spec(
            "model",
            "large",
            vec![
                choice("large", effort("medium", &["medium", "ultra"])),
                choice("small", effort("low", &["low", "medium"])),
            ],
        )];
        let layer = |pairs: &[(&str, &str)]| -> Settings {
            pairs
                .iter()
                .map(|(k, v)| ((*k).into(), (*v).into()))
                .collect()
        };
        let resolved = |session: &Settings, defaults: &Settings| -> Vec<String> {
            resolve(&specs, &[session, defaults])
                .iter()
                .map(|(_, c)| c.id.clone())
                .collect()
        };
        let none = Settings::new();
        assert_eq!(resolved(&none, &none), ["large", "medium"]);
        let defaults = layer(&[("model", "small"), ("effort", "medium")]);
        assert_eq!(resolved(&none, &defaults), ["small", "medium"]);
        let session = layer(&[("effort", "ultra")]);
        assert_eq!(resolved(&session, &none), ["large", "ultra"]);
        // The small model has no such level, so the next layer decides.
        assert_eq!(resolved(&session, &defaults), ["small", "medium"]);
        assert_eq!(resolved(&layer(&[("model", "gone")]), &none)[0], "large");

        assert!(offers(&specs, "effort") && !offers(&specs, "speed"));
        assert!(accepts(&specs, "effort", "ultra"));
        assert!(!accepts(&specs, "effort", "huge"));
        assert!(!accepts(&specs, "medium", "effort"));
    }
}
