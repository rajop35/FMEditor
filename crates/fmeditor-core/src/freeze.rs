use crate::model::{Entity, EntityId, EntityKind, FieldPath, FieldValue};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::Path,
};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FreezeRule {
    pub entity_id: EntityId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub uid: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<EntityKind>,
    pub field: FieldPath,
    pub value: FieldValue,
}

impl FreezeRule {
    pub fn new(entity_id: EntityId, field: FieldPath, value: FieldValue) -> Self {
        Self { entity_id, uid: None, kind: None, field, value }
    }

    pub fn for_entity(entity: &Entity, field: FieldPath, value: FieldValue) -> Self {
        let uid = entity.field("uid").and_then(FieldValue::as_f64).map(|v| v as i64).filter(|&u| u > 0);
        Self { entity_id: entity.id, uid, kind: Some(entity.kind), field, value }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct FreezeManager {
    pub save_fingerprint: String,
    pub rules: Vec<FreezeRule>,
}

impl FreezeManager {
    pub fn add(&mut self, rule: FreezeRule) {
        self.remove(rule.entity_id, &rule.field);
        if let Some(uid) = rule.uid.filter(|&u| u > 0) {
            self.rules.retain(|r| {
                r.uid != Some(uid)
                    || &r.field != &rule.field
                    || (r.kind.is_some() && rule.kind.is_some() && r.kind != rule.kind)
            });
        }
        self.rules.push(rule);
    }

    pub fn remove(&mut self, id: EntityId, field: &FieldPath) {
        self.rules.retain(|r| r.entity_id != id || &r.field != field);
    }

    /// Inserts or replaces many freeze rules in `O(N + M)` time instead of calling `add()`
    /// in a loop (`O(N * M)` linear scans). Deduplicates by `(entity_id, field)` and, when a
    /// positive UID is present, by `(kind, uid, field)`. Returns the number of rules processed.
    pub fn upsert_batch(&mut self, incoming: impl IntoIterator<Item = FreezeRule>) -> usize {
        let mut by_entity: HashMap<(EntityId, FieldPath), usize> = HashMap::with_capacity(self.rules.len());
        let mut by_uid: HashMap<(Option<EntityKind>, i64, FieldPath), usize> = HashMap::with_capacity(self.rules.len());
        for (idx, r) in self.rules.iter().enumerate() {
            by_entity.insert((r.entity_id, r.field.clone()), idx);
            if let Some(uid) = r.uid.filter(|&u| u > 0) {
                by_uid.insert((r.kind, uid, r.field.clone()), idx);
            }
        }
        let mut processed = 0usize;
        for rule in incoming {
            processed += 1;
            let ent_key = (rule.entity_id, rule.field.clone());
            let uid_key = rule.uid.filter(|&u| u > 0).map(|u| (rule.kind, u, rule.field.clone()));
            let existing_idx = by_entity
                .get(&ent_key)
                .copied()
                .or_else(|| uid_key.as_ref().and_then(|k| by_uid.get(k).copied()));
            if let Some(idx) = existing_idx {
                self.rules[idx] = rule;
                by_entity.insert(ent_key, idx);
                if let Some(k) = uid_key {
                    by_uid.insert(k, idx);
                }
            } else {
                let idx = self.rules.len();
                self.rules.push(rule);
                by_entity.insert(ent_key, idx);
                if let Some(k) = uid_key {
                    by_uid.insert(k, idx);
                }
            }
        }
        processed
    }

    pub fn clear(&mut self) {
        self.rules.clear();
    }

    pub fn is_frozen(&self, id: EntityId, field: &FieldPath) -> bool {
        self.rules.iter().any(|r| r.entity_id == id && &r.field == field)
    }

    pub fn is_safe_live_field(field: &str) -> bool {
        !matches!(
            field,
            "traits_mask"
                | "contract.signed_year"
                | "contract.expiry_year"
                | "contract.years_remaining"
                | "contract.squad_status"
        ) && !field.starts_with("roles.")
    }

    /// Drops any legacy/unbound rule lacking a positive UID or targeting a field not safely
    /// writable in Live FM26 memory. Returns the number of rules removed.
    pub fn retain_live_uid_rules(&mut self) -> usize {
        let before = self.rules.len();
        self.rules
            .retain(|r| r.uid.is_some_and(|u| u > 0) && Self::is_safe_live_field(r.field.as_str()));
        before - self.rules.len()
    }

    /// Rebinds freeze rules after live entity indices shift (across reloads/seasons)
    /// using the persistent FM `uid` + `EntityKind`. Returns `true` if any rule updated.
    pub fn rebind_by_uid(&mut self, entities: &[Entity]) -> bool {
        if self.rules.is_empty() || entities.is_empty() {
            return false;
        }
        let mut by_uid: HashMap<(EntityKind, i64), EntityId> = HashMap::with_capacity(entities.len());
        let mut any_uid: HashMap<i64, EntityId> = HashMap::with_capacity(entities.len());
        for entity in entities {
            if let Some(uid) = entity.field("uid").and_then(FieldValue::as_f64).map(|v| v as i64).filter(|&u| u > 0) {
                by_uid.insert((entity.kind, uid), entity.id);
                any_uid.entry(uid).or_insert(entity.id);
            }
        }
        let mut changed = false;
        for rule in &mut self.rules {
            let Some(uid) = rule.uid.filter(|&u| u > 0) else {
                continue;
            };
            let matched = match rule.kind {
                Some(kind) => by_uid.get(&(kind, uid)).copied(),
                None => any_uid.get(&uid).copied(),
            };
            if let Some(new_id) = matched {
                if rule.entity_id != new_id {
                    rule.entity_id = new_id;
                    changed = true;
                }
            }
        }
        changed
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

    /// Loads freeze rules from a persistent live profile without clearing them
    /// when a save file's byte fingerprint changes on in-game saves.
    pub fn load_persistent(path: &Path, profile: &str) -> anyhow::Result<Self> {
        let mut manager: Self = toml::from_str(&fs::read_to_string(path)?)?;
        manager.save_fingerprint = profile.to_owned();
        Ok(manager)
    }
}

pub fn default_freeze_path(save_fingerprint: &str) -> Option<std::path::PathBuf> {
    let safe_fingerprint: String = save_fingerprint.chars().filter(|ch| ch.is_ascii_alphanumeric() || *ch == '-' || *ch == '_').collect();
    dirs::data_local_dir().map(|path| path.join("fmeditor/freezes").join(format!("{safe_fingerprint}.toml")))
}

pub fn default_live_freeze_path() -> Option<std::path::PathBuf> {
    default_freeze_path("live-fm26")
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
        manager.add(FreezeRule::new(id, frozen.clone(), FieldValue::U8(15)));
        let changed = manager.sync_frozen_values(id, &[(frozen.clone(), FieldValue::U8(20)), (unfrozen, FieldValue::U8(20))].into());

        assert!(changed);
        assert_eq!(manager.rules[0].value, FieldValue::U8(20));
        assert!(!manager.sync_frozen_values(id, &[(frozen, FieldValue::U8(20))].into()));
    }

    #[test]
    fn rebind_by_uid_updates_shifted_live_entity_ids() {
        let old_id = EntityId(0x4000_0001);
        let new_id = EntityId(0x4000_0199);
        let player = Entity {
            id: new_id,
            kind: EntityKind::Player,
            name: "Gavi".into(),
            fields: [(FieldPath::from("uid"), FieldValue::I64(67281910))].into(),
        };
        let mut manager = FreezeManager::default();
        manager.add(FreezeRule {
            entity_id: old_id,
            uid: Some(67281910),
            kind: Some(EntityKind::Player),
            field: FieldPath::from("attributes.technical.passing"),
            value: FieldValue::U8(20),
        });

        assert!(manager.rebind_by_uid(&[player]));
        assert_eq!(manager.rules[0].entity_id, new_id);
        assert!(!manager.rebind_by_uid(&[]));
    }

    #[test]
    fn retain_live_uid_rules_drops_legacy_unbound_and_unsafe_rules() {
        let mut manager = FreezeManager {
            save_fingerprint: "live-fm26".into(),
            rules: vec![
                FreezeRule::new(EntityId(0x1000_0001), FieldPath::from("attributes.technical.passing"), FieldValue::U8(20)),
                FreezeRule {
                    entity_id: EntityId(0x1000_0002),
                    uid: Some(99999),
                    kind: Some(EntityKind::Player),
                    field: FieldPath::from("traits_mask"),
                    value: FieldValue::U64(1),
                },
                FreezeRule {
                    entity_id: EntityId(0x1000_0003),
                    uid: Some(12345),
                    kind: Some(EntityKind::Player),
                    field: FieldPath::from("attributes.hidden.professionalism"),
                    value: FieldValue::U8(20),
                },
            ],
        };

        let removed = manager.retain_live_uid_rules();
        assert_eq!(removed, 2);
        assert_eq!(manager.rules.len(), 1);
        assert_eq!(manager.rules[0].uid, Some(12345));
    }

    #[test]
    fn upsert_batch_dedups_and_scales_linearly() {
        let mut manager = FreezeManager::default();
        let mut initial = Vec::with_capacity(20_000);
        for i in 0..20_000u32 {
            initial.push(FreezeRule {
                entity_id: EntityId(0x1000_0000 + i),
                uid: Some(i64::from(100_000 + i)),
                kind: Some(EntityKind::Player),
                field: FieldPath::from_static("attributes.technical.passing"),
                value: FieldValue::U8(15),
            });
        }
        let start = std::time::Instant::now();
        manager.upsert_batch(initial);
        assert_eq!(manager.rules.len(), 20_000);

        // Re-upsert half with shifted entity_id (same UID) + 100 brand-new rules.
        let mut updates = Vec::with_capacity(10_100);
        for i in 0..10_000u32 {
            updates.push(FreezeRule {
                entity_id: EntityId(0x1005_0000 + i),
                uid: Some(i64::from(100_000 + i)),
                kind: Some(EntityKind::Player),
                field: FieldPath::from_static("attributes.technical.passing"),
                value: FieldValue::U8(20),
            });
        }
        for i in 20_000..20_100u32 {
            updates.push(FreezeRule {
                entity_id: EntityId(0x1000_0000 + i),
                uid: Some(i64::from(100_000 + i)),
                kind: Some(EntityKind::Player),
                field: FieldPath::from_static("attributes.technical.passing"),
                value: FieldValue::U8(18),
            });
        }
        manager.upsert_batch(updates);
        let elapsed = start.elapsed();
        assert_eq!(manager.rules.len(), 20_100);
        assert_eq!(manager.rules[0].value, FieldValue::U8(20));
        assert_eq!(manager.rules[0].entity_id, EntityId(0x1005_0000));
        assert!(elapsed.as_millis() < 2_000, "upsert_batch took {elapsed:?}");
    }
}
