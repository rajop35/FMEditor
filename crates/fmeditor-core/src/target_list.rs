use crate::model::{Entity, EntityKind, FieldValue};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetEntry {
    pub name: String,
    #[serde(default)]
    pub uid: Option<i64>,
}

impl TargetEntry {
    pub fn from_entity(entity: &Entity) -> Self {
        let uid = entity.field("uid").and_then(FieldValue::as_f64).map(|v| v as i64);
        Self {
            name: entity.name.clone(),
            uid,
        }
    }

    pub fn matches(&self, entity: &Entity) -> bool {
        if let (Some(want_uid), Some(have_uid)) = (
            self.uid,
            entity.field("uid").and_then(FieldValue::as_f64).map(|v| v as i64),
        ) {
            if want_uid > 0 && want_uid == have_uid {
                return true;
            }
        }
        entity.name.eq_ignore_ascii_case(&self.name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetList {
    pub name: String,
    #[serde(default)]
    pub kind: Option<EntityKind>,
    #[serde(default)]
    pub entries: Vec<TargetEntry>,
}

impl TargetList {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            kind: None,
            entries: Vec::new(),
        }
    }

    pub fn with_kind(name: impl Into<String>, kind: EntityKind) -> Self {
        Self {
            name: name.into(),
            kind: Some(kind),
            entries: Vec::new(),
        }
    }

    pub fn try_add_entity(&mut self, entity: &Entity) -> Result<bool, String> {
        if self.entries.is_empty() {
            self.kind = Some(entity.kind);
        } else {
            match self.kind {
                Some(kind) if kind != entity.kind => {
                    return Err(format!(
                        "List '{}' already holds {:?}(s); cannot add a {:?}.",
                        self.name, kind, entity.kind
                    ));
                }
                None => {
                    return Err(format!(
                        "List '{}' has entries but no known entity type; clear it before adding a {:?}.",
                        self.name, entity.kind
                    ));
                }
                Some(_) => {}
            }
        }

        if self.entries.iter().any(|entry| entry.matches(entity)) {
            return Ok(false);
        }
        self.entries.push(TargetEntry::from_entity(entity));
        Ok(true)
    }

    /// O(N) bulk add with HashSet deduplication (avoids O(N²) UI freezes when adding whole leagues/clubs).
    pub fn try_add_many(&mut self, entities: &[&Entity]) -> Result<(usize, usize), String> {
        use std::collections::HashSet;
        let mut seen_uids: HashSet<i64> = self
            .entries
            .iter()
            .filter_map(|e| e.uid.filter(|&u| u > 0))
            .collect();
        let mut seen_names: HashSet<String> = self
            .entries
            .iter()
            .map(|e| e.name.to_ascii_lowercase())
            .collect();

        let mut added = 0usize;
        let mut skipped = 0usize;
        for entity in entities {
            if self.entries.is_empty() {
                self.kind = Some(entity.kind);
            } else {
                match self.kind {
                    Some(kind) if kind != entity.kind => {
                        return Err(format!(
                            "List '{}' already holds {:?}(s); cannot add a {:?}.",
                            self.name, kind, entity.kind
                        ));
                    }
                    None => {
                        return Err(format!(
                            "List '{}' has entries but no known entity type; clear it before adding a {:?}.",
                            self.name, entity.kind
                        ));
                    }
                    Some(_) => {}
                }
            }
            let uid = entity.field("uid").and_then(FieldValue::as_f64).map(|v| v as i64).filter(|&u| u > 0);
            let name_lc = entity.name.to_ascii_lowercase();
            let dup = uid.is_some_and(|u| seen_uids.contains(&u)) || seen_names.contains(&name_lc);
            if dup {
                skipped += 1;
                continue;
            }
            if let Some(u) = uid {
                seen_uids.insert(u);
            }
            seen_names.insert(name_lc);
            self.entries.push(TargetEntry::from_entity(entity));
            added += 1;
        }
        Ok((added, skipped))
    }

    pub fn remove_by_name(&mut self, name: &str) {
        self.entries.retain(|e| !e.name.eq_ignore_ascii_case(name));
        if self.entries.is_empty() {
            self.kind = None;
        }
    }

    pub fn clear_entries(&mut self) {
        self.entries.clear();
        self.kind = None;
    }

    pub fn resolve<'a>(&self, entities: &'a [Entity]) -> Vec<&'a Entity> {
        let Some(kind) = self.kind else {
            return Vec::new();
        };
        if self.entries.is_empty() {
            return Vec::new();
        }
        use std::collections::HashSet;
        let uid_set: HashSet<i64> = self
            .entries
            .iter()
            .filter_map(|e| e.uid.filter(|&u| u > 0))
            .collect();
        let name_set: HashSet<String> = self
            .entries
            .iter()
            .map(|e| e.name.to_ascii_lowercase())
            .collect();
        entities
            .iter()
            .filter(|e| {
                if e.kind != kind {
                    return false;
                }
                if let Some(uid) = e.field("uid").and_then(FieldValue::as_f64).map(|v| v as i64) {
                    if uid > 0 && uid_set.contains(&uid) {
                        return true;
                    }
                }
                name_set.contains(&e.name.to_ascii_lowercase())
            })
            .collect()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetListStore {
    #[serde(default)]
    pub lists: Vec<TargetList>,
    #[serde(default)]
    pub last_used: Option<String>,
}

impl TargetListStore {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        Ok(toml::from_str(&fs::read_to_string(path)?)?)
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, toml::to_string_pretty(self)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn get_mut(&mut self, name: &str) -> Option<&mut TargetList> {
        self.lists.iter_mut().find(|l| l.name.eq_ignore_ascii_case(name))
    }

    pub fn get(&self, name: &str) -> Option<&TargetList> {
        self.lists.iter().find(|l| l.name.eq_ignore_ascii_case(name))
    }

    pub fn delete(&mut self, name: &str) {
        self.lists.retain(|l| !l.name.eq_ignore_ascii_case(name));
        if self.last_used.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(name)) {
            self.last_used = None;
        }
    }

    pub fn set_last_used(&mut self, name: impl Into<String>) {
        let name = name.into();
        if self.get(&name).is_some() {
            self.last_used = Some(name);
        }
    }
}

pub fn default_target_lists_path() -> Option<PathBuf> {
    dirs::config_dir().map(|p| p.join("fmeditor/target_lists.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EntityId, FieldPath};

    fn entity(id: u32, kind: EntityKind, name: &str, uid: Option<i64>) -> Entity {
        let fields = uid
            .map(|uid| [(FieldPath::from("uid"), FieldValue::I64(uid))].into())
            .unwrap_or_default();
        Entity {
            id: EntityId(id),
            kind,
            name: name.into(),
            fields,
        }
    }

    #[test]
    fn target_list_matches_by_uid_or_name_and_roundtrips() {
        let mut store = TargetListStore::default();
        let mut list = TargetList::new("La Liga Giants");
        assert!(list.try_add_entity(&entity(1, EntityKind::Club, "Barcelona", Some(1708))).unwrap());
        assert!(list.try_add_entity(&entity(2, EntityKind::Club, "Atlético Madrid", Some(1687))).unwrap());
        assert!(!list.try_add_entity(&entity(3, EntityKind::Club, "FC Barcelona", Some(1708))).unwrap());
        assert_eq!(list.entries.len(), 2);

        let mut name_dedup = TargetList::new("Name fallback");
        assert!(name_dedup.try_add_entity(&entity(4, EntityKind::Staff, "Coach", None)).unwrap());
        assert!(!name_dedup.try_add_entity(&entity(5, EntityKind::Staff, "cOaCh", None)).unwrap());
        store.lists.push(list);

        let serialized = toml::to_string_pretty(&store).unwrap();
        let reloaded: TargetListStore = toml::from_str(&serialized).unwrap();
        assert_eq!(reloaded, store);

        let barca = entity(99, EntityKind::Club, "Barcelona", Some(1708));
        assert_eq!(reloaded.lists[0].resolve(&[barca]).len(), 1);
    }

    #[test]
    fn empty_list_locks_to_first_added_entity_kind() {
        let mut list = TargetList::new("My targets");
        assert_eq!(list.kind, None);
        assert!(list.resolve(&[entity(1, EntityKind::Player, "A Player", Some(10))]).is_empty());
        assert!(list.try_add_entity(&entity(1, EntityKind::Player, "A Player", Some(10))).unwrap());
        assert_eq!(list.kind, Some(EntityKind::Player));
    }

    #[test]
    fn non_empty_list_rejects_other_entity_kinds_without_mutating() {
        let mut list = TargetList::new("Players");
        list.try_add_entity(&entity(1, EntityKind::Player, "A Player", Some(10))).unwrap();
        let original = list.clone();

        assert!(list.try_add_entity(&entity(2, EntityKind::Club, "A Club", Some(20))).is_err());
        assert_eq!(list, original);
        assert!(list.try_add_entity(&entity(3, EntityKind::Staff, "A Staff Member", Some(30))).is_err());
        assert_eq!(list, original);
    }

    #[test]
    fn removing_or_clearing_last_entry_resets_kind() {
        let mut list = TargetList::new("Flexible");
        list.try_add_entity(&entity(1, EntityKind::Player, "A Player", Some(10))).unwrap();
        list.remove_by_name("a player");
        assert_eq!(list.kind, None);
        assert!(list.try_add_entity(&entity(2, EntityKind::Club, "A Club", Some(20))).unwrap());
        assert_eq!(list.kind, Some(EntityKind::Club));

        list.clear_entries();
        assert_eq!(list.kind, None);
        assert!(list.try_add_entity(&entity(3, EntityKind::Club, "A New Club", Some(30))).unwrap());
        assert_eq!(list.kind, Some(EntityKind::Club));
    }

    #[test]
    fn legacy_kind_string_deserializes_as_some() {
        let old_file = r#"
            [[lists]]
            name = "La Liga"
            kind = "club"

            [[lists.entries]]
            name = "Barcelona"
            uid = 1708
        "#;
        let store: TargetListStore = toml::from_str(old_file).unwrap();
        assert_eq!(store.lists[0].kind, Some(EntityKind::Club));
        assert_eq!(store.lists[0].entries[0].uid, Some(1708));
    }

    #[test]
    fn empty_list_without_kind_roundtrips() {
        let store = TargetListStore {
            lists: vec![TargetList::new("Flexible")],
            last_used: None,
        };
        let encoded = toml::to_string(&store).unwrap();
        let decoded: TargetListStore = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded, store);
    }

    #[test]
    fn last_used_list_persists_and_clears_on_delete() {
        let mut store = TargetListStore::default();
        store.lists.push(TargetList::new("Barca Squad"));
        store.set_last_used("Barca Squad");
        assert_eq!(store.last_used.as_deref(), Some("Barca Squad"));

        let text = toml::to_string_pretty(&store).unwrap();
        let mut loaded: TargetListStore = toml::from_str(&text).unwrap();
        assert_eq!(loaded.last_used.as_deref(), Some("Barca Squad"));

        loaded.delete("barca squad");
        assert_eq!(loaded.last_used, None);
    }
}
