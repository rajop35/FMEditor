mod club;
mod field;
mod player;
mod staff;

pub use club::*;
pub use field::*;
pub use player::*;
pub use staff::*;

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct EntityId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntityKind {
    Player,
    Staff,
    Club,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entity {
    pub id: EntityId,
    pub kind: EntityKind,
    pub name: String,
    pub fields: BTreeMap<FieldPath, FieldValue>,
}

impl Entity {
    pub fn field(&self, path: &str) -> Option<&FieldValue> {
        self.fields.get(&FieldPath(path.to_owned()))
    }
}
