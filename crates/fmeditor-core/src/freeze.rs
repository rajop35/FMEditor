use crate::model::{EntityId, FieldPath, FieldValue};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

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
    pub fn is_frozen(&self, id: EntityId, field: &FieldPath) -> bool {
        self.rules.iter().any(|r| r.entity_id == id && &r.field == field)
    }
    pub fn sync_frozen_values(&mut self, id: EntityId, values: &BTreeMap<FieldPath, FieldValue>) -> bool {
        let mut changed = false;
        for rule in self.rules.iter_mut().filter(|rule| rule.entity_id == id) {
            if let Some(value) = values.get(&rule.field) {
                if rule.value != *value {
                    rule.value = value.clone();
                    changed = true;
                }
            }
        }
        changed
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_updates_only_matching_existing_freeze_rules() {
        let id = EntityId(4);
        let frozen = FieldPath::from("attributes.technical.finishing");
        let unfrozen = FieldPath::from("attributes.technical.passing");
        let mut manager = FreezeManager::default();
        manager.add(FreezeRule { entity_id: id, field: frozen.clone(), value: FieldValue::U8(15) });
        let changed = manager.sync_frozen_values(id, &[(frozen.clone(), FieldValue::U8(20)), (unfrozen, FieldValue::U8(20))].into());

        assert!(changed);
        assert_eq!(manager.rules[0].value, FieldValue::U8(20));
        assert!(!manager.sync_frozen_values(id, &[(frozen, FieldValue::U8(20))].into()));
    }
}
