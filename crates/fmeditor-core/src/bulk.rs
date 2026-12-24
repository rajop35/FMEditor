use crate::model::{numeric_bounds, Entity, EntityId, FieldPath, FieldValue};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "operation", content = "value", rename_all = "snake_case")]
pub enum BulkOp {
    Set(FieldValue), SetBool(bool), Add(f64), Sub(f64), Multiply(f64), Percent(f64),
    Floor(f64), Cap(f64), Clamp { min: f64, max: f64 }, Randomize { min: f64, max: f64, seed: u64 },
    ExtendContractYears(u8), TransferToClub(u32), AddTraits(Vec<String>), RemoveTraits(Vec<String>),
    HealInjury, ClearBan, MaxMoraleAndFitness,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DiffStatus { Changed, Unchanged, Clamped, Skipped }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BulkDiffEntry {
    pub entity_id: EntityId,
    pub entity_name: String,
    pub field: FieldPath,
    pub old: Option<FieldValue>,
    pub new: Option<FieldValue>,
    pub status: DiffStatus,
    pub warning: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct BulkDiffPreview { pub entries: Vec<BulkDiffEntry>, pub warnings: Vec<String> }

pub fn preview_bulk_edit(entities: &[Entity], field: &FieldPath, operation: &BulkOp) -> BulkDiffPreview {
    let mut preview = BulkDiffPreview::default();
    for entity in entities {
        let old = entity.fields.get(field).cloned();
        let calculated = old.as_ref().and_then(|value| transform(value, field, operation, entity.id));
        let (new, status, warning) = match (old.as_ref(), calculated) {
            (None, _) => (None, DiffStatus::Skipped, Some("field is absent".into())),
            (Some(_), None) => (None, DiffStatus::Skipped, Some("operation is incompatible with this field".into())),
            (Some(old), Some((new, clamped))) => {
                let status = if old == &new { DiffStatus::Unchanged } else if clamped { DiffStatus::Clamped } else { DiffStatus::Changed };
                (Some(new), status, None)
            }
        };
        if let Some(message) = &warning { preview.warnings.push(format!("{}: {message}", entity.name)); }
        preview.entries.push(BulkDiffEntry { entity_id: entity.id, entity_name: entity.name.clone(), field: field.clone(), old, new, status, warning });
    }
    preview
}

fn transform(old: &FieldValue, field: &FieldPath, op: &BulkOp, entity_id: EntityId) -> Option<(FieldValue, bool)> {
    let numeric = old.as_f64();
    let raw = match op {
        BulkOp::Set(value) => {
            if std::mem::discriminant(old) != std::mem::discriminant(value) { return None; }
            if let (Some(number), Some((min, max))) = (value.as_f64(), numeric_bounds(field)) {
                let bounded = number.clamp(min, max);
                return Some((value.with_numeric(bounded)?, bounded != number));
            }
            return Some((value.clone(), false));
        }
        BulkOp::SetBool(flag) => {
            if !matches!(old, FieldValue::Bool(_)) { return None; }
            return Some((FieldValue::Bool(*flag), false));
        }
        BulkOp::Add(v) => numeric? + v,
        BulkOp::Sub(v) => numeric? - v,
        BulkOp::Multiply(v) => numeric? * v,
        BulkOp::Percent(v) => numeric? * (1.0 + v / 100.0),
        BulkOp::Floor(v) => numeric?.max(*v),
        BulkOp::Cap(v) => numeric?.min(*v),
        BulkOp::Clamp { min, max } if min <= max => numeric?.clamp(*min, *max),
        BulkOp::Randomize { min, max, seed } if min <= max => {
            let mut x = seed.wrapping_add(u64::from(entity_id.0));
            x ^= x << 13; x ^= x >> 7; x ^= x << 17;
            min + (x as f64 / u64::MAX as f64) * (max - min)
        }
        BulkOp::ExtendContractYears(years) if field.0 == "contract.years_remaining" => numeric? + f64::from(*years),
        BulkOp::TransferToClub(club) if field.0 == "club_id" && *club <= i32::MAX as u32 && matches!(old, FieldValue::I32(_)) => return Some((FieldValue::I32(*club as i32), false)),
        BulkOp::HealInjury if field.0 == "status.injured" => return Some((FieldValue::Bool(false), false)),
        BulkOp::ClearBan if field.0 == "status.banned" => return Some((FieldValue::Bool(false), false)),
        BulkOp::MaxMoraleAndFitness if field.0 == "condition.morale" || field.0 == "condition.fitness" => 100.0,
        BulkOp::AddTraits(additions) if field.0 == "traits" => {
            let FieldValue::String(value) = old else { return None };
            let mut traits: Vec<_> = value.split(',').map(str::trim).filter(|s| !s.is_empty()).map(str::to_owned).collect();
            for item in additions { if !traits.contains(item) { traits.push(item.clone()); } }
            return Some((FieldValue::String(traits.join(", ")), false));
        }
        BulkOp::RemoveTraits(removals) if field.0 == "traits" => {
            let FieldValue::String(value) = old else { return None };
            let result = value.split(',').map(str::trim).filter(|s| !s.is_empty() && !removals.iter().any(|r| r == s)).collect::<Vec<_>>().join(", ");
            return Some((FieldValue::String(result), false));
        }
        _ => return None,
    };
    if !raw.is_finite() { return None; }
    let bounded = numeric_bounds(field).map_or(raw, |(min, max)| raw.clamp(min, max));
    let converted = old.with_numeric(bounded)?;
    Some((converted.clone(), bounded != raw || converted.as_f64() != Some(bounded)))
}

pub fn changes_from_preview(preview: &BulkDiffPreview) -> BTreeMap<EntityId, BTreeMap<FieldPath, FieldValue>> {
    let mut changes = BTreeMap::new();
    for entry in &preview.entries {
        if matches!(entry.status, DiffStatus::Changed | DiffStatus::Clamped) {
            if let Some(value) = &entry.new { changes.entry(entry.entity_id).or_insert_with(BTreeMap::new).insert(entry.field.clone(), value.clone()); }
        }
    }
    changes
}

pub fn transaction_from_preview(preview: &BulkDiffPreview) -> BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)> {
    let mut transaction = BTreeMap::new();
    for entry in &preview.entries {
        if matches!(entry.status, DiffStatus::Changed | DiffStatus::Clamped) {
            if let (Some(old), Some(new)) = (&entry.old, &entry.new) {
                let pair = transaction.entry(entry.entity_id).or_insert_with(|| (BTreeMap::new(), BTreeMap::new()));
                pair.0.insert(entry.field.clone(), old.clone());
                pair.1.insert(entry.field.clone(), new.clone());
            }
        }
    }
    transaction
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_clamps_player_attributes_and_skips_missing_fields() {
        let e = Entity { id: EntityId(1), kind: crate::model::EntityKind::Player, name: "Test".into(), fields: [(FieldPath::from("a"), FieldValue::U8(19))].into() };
        let result = preview_bulk_edit(&[e], &FieldPath::from("attributes.technical.finishing"), &BulkOp::Add(5.0));
        assert_eq!(result.entries[0].status, DiffStatus::Skipped);
        let e = Entity { id: EntityId(2), kind: crate::model::EntityKind::Player, name: "Test".into(), fields: [(FieldPath::from("attributes.technical.finishing"), FieldValue::U8(19))].into() };
        let result = preview_bulk_edit(&[e], &FieldPath::from("attributes.technical.finishing"), &BulkOp::Add(5.0));
        assert_eq!(result.entries[0].new, Some(FieldValue::U8(20)));
        assert_eq!(result.entries[0].status, DiffStatus::Clamped);
    }
}
