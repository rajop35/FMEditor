use crate::model::{EntityId, FieldPath, FieldValue};
use serde::{Deserialize, Serialize};
use std::{fs, path::Path};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FreezeRule {
    pub entity_id: EntityId,
    pub field: FieldPath,
    pub value: FieldValue,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FreezeManager {
    pub save_fingerprint: String,
    pub rules: Vec<FreezeRule>,
}

impl FreezeManager {
    pub fn add(&mut self, rule: FreezeRule) { self.remove(rule.entity_id, &rule.field); self.rules.push(rule); }
    pub fn remove(&mut self, id: EntityId, field: &FieldPath) { self.rules.retain(|r| r.entity_id != id || &r.field != field); }
    pub fn drifted(&self, id: EntityId, field: &FieldPath, actual: &FieldValue) -> Option<&FreezeRule> {
        self.rules.iter().find(|r| r.entity_id == id && &r.field == field && &r.value != actual)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, toml::to_string_pretty(self)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn load(path: &Path, fingerprint: &str) -> anyhow::Result<Self> {
        let mut manager: Self = toml::from_str(&fs::read_to_string(path)?)?;
        if manager.save_fingerprint != fingerprint {
            manager.rules.clear();
            manager.save_fingerprint = fingerprint.to_owned();
        }
        Ok(manager)
    }
}

pub fn default_freeze_path(save_fingerprint: &str) -> Option<std::path::PathBuf> {
    let safe_fingerprint: String = save_fingerprint.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_').collect();
    dirs::data_local_dir().map(|path| path.join("fmeditor/freezes").join(format!("{safe_fingerprint}.toml")))
}
