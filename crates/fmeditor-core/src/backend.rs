use crate::{
    freeze::FreezeRule,
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, sync::Arc};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendMode {
    Demo,
    LiveReadOnly,
    LiveReadWrite,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentInfo {
    pub pid: Option<u32>,
    pub process_name: Option<String>,
    pub module_path: Option<String>,
    pub image_size: Option<u32>,
    pub timestamp: Option<u32>,
    pub product_version: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Diagnostic {
    pub severity: String,
    pub message: String,
    pub remediation: Option<String>,
}

#[derive(Debug, Error)]
pub enum BackendError {
    #[error("operation is not permitted in {0:?} mode")]
    ReadOnly(BackendMode),
    #[error("entity {0:?} was not found")]
    NotFound(EntityId),
    #[error("field {0} was not found")]
    FieldNotFound(FieldPath),
    #[error("write verification failed for {0}")]
    VerificationFailed(FieldPath),
    #[error("invalid field value for {0}")]
    InvalidValue(FieldPath),
    #[error("backend error: {0}")]
    Other(String),
}

pub trait GameBackend: Send + Sync {
    fn mode(&self) -> BackendMode;
    fn attachment(&self) -> Option<AttachmentInfo>;
    fn diagnostics(&self) -> Vec<Diagnostic>;
    fn list_entities(&self, kind: EntityKind) -> Result<Vec<Entity>, BackendError>;
    /// Zero-copy shared view of entities when supported by the backend.
    fn list_entities_arc(&self, kind: EntityKind) -> Result<Arc<Vec<Entity>>, BackendError> {
        Ok(Arc::new(self.list_entities(kind)?))
    }
    fn entity_count(&self, kind: EntityKind) -> usize {
        self.list_entities(kind).map(|entities| entities.len()).unwrap_or(0)
    }
    fn get_entity(&self, id: EntityId) -> Result<Entity, BackendError>;
    fn read_fields(&self, id: EntityId, fields: &[FieldPath]) -> Result<BTreeMap<FieldPath, FieldValue>, BackendError>;
    fn apply_changes(&self, id: EntityId, expected: &BTreeMap<FieldPath, FieldValue>, changes: &BTreeMap<FieldPath, FieldValue>) -> Result<(), BackendError>;
    fn apply_batch(&self, changes: &BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)>) -> Result<(), BackendError>;

    /// Returns `true` when live memory pointers moved/went stale (e.g. FM26 reloaded a save)
    /// and writes have been paused pending a clean re-attach.
    fn needs_resync(&self) -> bool {
        false
    }

    /// Returns `true` while live memory writes are temporarily paused because FM26 is writing a save file.
    fn is_saving_paused(&self) -> bool {
        false
    }

    /// Enforces freeze rules by reading current values per entity and immediately restoring
    /// drifted fields without an expected-value race guard so concurrent in-game changes on
    /// one entity cannot abort restoring other frozen entities. Returns restored entity count.
    fn enforce_freezes(&self, rules: &[FreezeRule]) -> usize {
        if !matches!(self.mode(), BackendMode::Demo | BackendMode::LiveReadWrite) || rules.is_empty() {
            return 0;
        }
        let mut by_entity: BTreeMap<EntityId, Vec<&FreezeRule>> = BTreeMap::new();
        for rule in rules {
            by_entity.entry(rule.entity_id).or_default().push(rule);
        }
        let empty_expected = BTreeMap::new();
        let mut restored_entities = 0usize;
        for (id, entity_rules) in by_entity {
            let fields: Vec<FieldPath> = entity_rules.iter().map(|r| r.field.clone()).collect();
            let Ok(actual) = self.read_fields(id, &fields) else {
                continue;
            };
            let mut changes = BTreeMap::new();
            for rule in entity_rules {
                if actual.get(&rule.field) != Some(&rule.value) {
                    changes.insert(rule.field.clone(), rule.value.clone());
                }
            }
            if !changes.is_empty() && self.apply_changes(id, &empty_expected, &changes).is_ok() {
                restored_entities += 1;
            }
        }
        restored_entities
    }
}
