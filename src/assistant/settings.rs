//! Catalog-driven assistant choices with an application default and explicit overrides.
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Effort {
    #[serde(rename = "reasoningEffort")]
    pub id: String,
    pub description: String,
}
impl Effort {
    pub fn label(&self) -> &str {
        effort_label(&self.id)
    }
}
pub fn effort_label(id: &str) -> &str {
    match id {
        "none" => "None",
        "minimal" => "Minimal",
        "low" => "Low",
        "medium" => "Medium",
        "high" => "High",
        "xhigh" => "Extra high",
        "max" => "Max",
        "ultra" => "Ultra",
        other => other,
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct ServiceTier {
    pub id: String,
    pub name: String,
    pub description: String,
}
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Model {
    #[serde(rename = "model")]
    pub id: String,
    #[serde(rename = "displayName")]
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "isDefault")]
    pub is_default: bool,
    #[serde(default, rename = "supportedReasoningEfforts")]
    pub efforts: Vec<Effort>,
    #[serde(default, rename = "defaultReasoningEffort")]
    pub default_effort: String,
    #[serde(default, rename = "serviceTiers")]
    pub tiers: Vec<ServiceTier>,
    #[serde(default, rename = "defaultServiceTier")]
    pub default_tier: Option<String>,
}
impl Model {
    pub fn initial_effort(&self) -> &str {
        if self.efforts.iter().any(|e| e.id == "low") {
            "low"
        } else {
            &self.default_effort
        }
    }
}
impl std::fmt::Display for Model {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}
fn generation(id: &str) -> Vec<u32> {
    id.strip_prefix("gpt-")
        .unwrap_or_default()
        .split('-')
        .next()
        .unwrap_or_default()
        .split('.')
        .map_while(|s| s.parse().ok())
        .collect()
}
/// The catalog has no release timestamp: choose the highest GPT generation,
/// prefer its catalog default on ties, and retain catalog order otherwise.
pub fn latest(models: &[Model]) -> Option<&Model> {
    models
        .iter()
        .enumerate()
        .max_by_key(|(i, m)| (generation(&m.id), m.is_default, std::cmp::Reverse(*i)))
        .map(|(_, m)| m)
}
pub const DEFAULT_MODEL: &str = "gpt-6.2-sol";

/// Use the requested application default when available, then the account default.
pub fn default_model(models: &[Model]) -> Option<&Model> {
    models
        .iter()
        .find(|m| m.id == DEFAULT_MODEL)
        .or_else(|| models.iter().find(|m| m.is_default))
        .or_else(|| latest(models))
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub auto_apply: bool,
    pub model: Option<String>,
    pub efforts: BTreeMap<String, String>,
    pub tiers: BTreeMap<String, String>,
    pub local: bool,
    pub local_url: String,
    pub local_model: Option<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            auto_apply: false,
            model: None,
            efforts: BTreeMap::new(),
            tiers: BTreeMap::new(),
            local: false,
            local_url: "http://127.0.0.1:1234/v1".into(),
            local_model: None,
        }
    }
}

impl Preferences {
    pub fn chosen_model(&self) -> Option<&str> {
        if self.local {
            self.local_model.as_deref()
        } else {
            self.model.as_deref()
        }
    }

    pub fn resolve<'a>(&self, models: &'a [Model]) -> Result<&'a Model, String> {
        match self.chosen_model() {
            Some(id) => models.iter().find(|m| m.id == id).ok_or_else(|| {
                format!("{id} is no longer available. Choose a model or use Default.")
            }),
            None if self.local => models
                .iter()
                .find(|m| m.is_default)
                .or_else(|| models.first())
                .ok_or_else(|| {
                    "The local server has no models. Load a model and reconnect.".into()
                }),
            None => default_model(models)
                .ok_or_else(|| "No available models. Reconnect to Codex.".into()),
        }
    }
    pub fn effort<'a>(&'a self, model: &'a Model) -> &'a str {
        self.efforts
            .get(&model.id)
            .filter(|id| model.efforts.iter().any(|e| &e.id == *id))
            .map(String::as_str)
            .unwrap_or_else(|| model.initial_effort())
    }
    pub fn tier<'a>(&'a self, model: &'a Model) -> Option<&'a str> {
        self.tiers
            .get(&model.id)
            .filter(|id| *id == "default" || model.tiers.iter().any(|t| &t.id == *id))
            .map(String::as_str)
            .or(Some("default"))
    }
    pub fn path() -> Option<PathBuf> {
        crate::compatibility::data_directory()
            .ok()
            .map(|p| p.join("assistant-preferences.json"))
    }
    pub fn load() -> Self {
        Self::path()
            .map(|path| Self::load_from(&path))
            .unwrap_or_default()
    }
    fn load_from(path: &std::path::Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| Self::parse(&bytes))
            .unwrap_or_default()
    }
    /// `None` for a file this build cannot read, such as a newer build's.
    fn parse(bytes: &[u8]) -> Option<Self> {
        (bytes.len() < 65536)
            .then(|| serde_json::from_slice(bytes).ok())
            .flatten()
    }
    pub fn save(&self) -> Result<(), String> {
        self.save_to(&Self::path().ok_or("No preferences directory")?)
    }
    fn save_to(&self, path: &std::path::Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        // A file this build cannot read is replaced only once a copy of it is kept.
        if let Ok(old) = std::fs::read(path)
            && Self::parse(&old).is_none()
        {
            let bad = path.with_extension("json.bad");
            crate::storage::write_atomic(&bad, &old).map_err(|e| {
                format!(
                    "this version cannot read {}, and a copy could not be kept as {}: {e}",
                    path.display(),
                    bad.display()
                )
            })?;
        }
        crate::storage::write_atomic(path, &serde_json::to_vec(self).map_err(|e| e.to_string())?)
    }
}
#[cfg(test)]
mod tests;
