use crate::{
    backend::{AttachmentInfo, BackendError, BackendMode, Diagnostic, GameBackend},
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
};
use std::{collections::BTreeMap, sync::RwLock};

pub struct MockFm26Backend {
    entities: RwLock<BTreeMap<EntityId, Entity>>,
}

impl Default for MockFm26Backend {
    fn default() -> Self {
        Self::new()
    }
}

impl MockFm26Backend {
    pub fn new() -> Self {
        let mut entities = BTreeMap::new();
        let clubs: Vec<_> = (0..12).map(|i| (100 + i, format!("Demo Club {:02}", i + 1))).collect();
        for (id, name) in &clubs {
            entities.insert(EntityId(*id), Entity {
                id: EntityId(*id), kind: EntityKind::Club, name: name.clone(),
                fields: fields([("reputation", FieldValue::I32(6_000 + (*id % 3_500) as i32)),
                    ("finances.balance", FieldValue::I64(25_000_000 + i64::from(*id) * 100_000)),
                    ("finances.transfer_budget", FieldValue::I64(5_000_000)),
                    ("finances.wage_budget", FieldValue::I64(1_000_000)),
                    ("finances.ffp_limit", FieldValue::I64(90_000_000)),
                    ("finances.ffp_spend", FieldValue::I64(54_000_000)),
                    ("finances.sugar_daddy", FieldValue::Bool(*id % 4 == 0)),
                    ("facilities.youth", FieldValue::U8(12)),
                    ("facilities.training", FieldValue::U8(14)),
                    ("facilities.medical", FieldValue::U8(13)),
                    ("facilities.recruitment", FieldValue::U8(12)),
                    ("stadium.capacity", FieldValue::I32(42_000)),
                    ("kits.home", FieldValue::Rgb { r: 190, g: 25, b: 40 }),
                    ("kits.away", FieldValue::Rgb { r: 235, g: 235, b: 235 }),
                    ("kits.third", FieldValue::Rgb { r: 25, g: 60, b: 120 })]),
            });
        }
        for i in 0..180u32 {
            let id = EntityId(1_000 + i);
            let (club_id, club_name) = &clubs[i as usize % clubs.len()];
            let age = 17 + (i % 19) as u8;
            let base = 7 + (i % 11) as u8;
            let mut values = vec![
                ("club_id".to_owned(), FieldValue::I32(*club_id as i32)),
                ("club_name".to_owned(), FieldValue::String(club_name.clone())),
                ("age".to_owned(), FieldValue::U8(age)),
                ("dob.year".to_owned(), FieldValue::I32(2026 - i32::from(age))),
                ("dob.day".to_owned(), FieldValue::I32(1 + ((i * 19) % 365) as i32)),
                ("height".to_owned(), FieldValue::I32(168 + (i % 30) as i32)),
                ("traits_mask".to_owned(), FieldValue::U64(0)),
                ("attributes.ca".to_owned(), FieldValue::U8(70 + (i % 90) as u8)),
                ("attributes.pa".to_owned(), FieldValue::U8(90 + (i % 110) as u8)),
                ("attributes.rca".to_owned(), FieldValue::U8(65 + (i % 90) as u8)),
                ("condition.morale".to_owned(), FieldValue::U8(if i % 17 == 0 { 14 } else { 65 })),
                ("condition.fitness".to_owned(), FieldValue::U8(if i % 23 == 0 { 58 } else { 91 })),
                ("condition.sharpness".to_owned(), FieldValue::U8(60 + (i % 40) as u8)),
                ("contract.years_remaining".to_owned(), FieldValue::U8(1 + (i % 5) as u8)),
                ("contract.wage".to_owned(), FieldValue::I64(5_000 + i64::from(i) * 100)),
                ("status.injured".to_owned(), FieldValue::Bool(i % 29 == 0)),
                ("status.banned".to_owned(), FieldValue::Bool(i % 37 == 0)),
                ("status.unhappy".to_owned(), FieldValue::Bool(i % 17 == 0)),
                ("status.on_loan".to_owned(), FieldValue::Bool(i % 13 == 0)),
                ("injury.days_remaining".to_owned(), FieldValue::U8(if i % 29 == 0 { 42 } else { 0 })),
                ("ban.matches_remaining".to_owned(), FieldValue::U8(if i % 37 == 0 { 2 } else { 0 })),
                ("footedness.left".to_owned(), FieldValue::U8(7 + (i % 14) as u8)),
                ("footedness.right".to_owned(), FieldValue::U8(7 + ((i + 5) % 14) as u8)),
                ("traits".to_owned(), FieldValue::String(if i % 5 == 0 { "Tries Long Range Passes".into() } else { String::new() })),
                ("nationality".to_owned(), FieldValue::String(["England", "Spain", "Brazil", "Germany", "France"][(i as usize) % 5].into())),
            ];
            let ability = 1 + (base % 19);
            for (category, names) in [
                ("technical", &["corners", "crossing", "dribbling", "finishing", "first_touch", "free_kicks", "heading", "long_shots", "long_throws", "marking", "passing", "penalty_taking", "tackling", "technique", "versatility"][..]),
                ("mental", &["aggression", "anticipation", "bravery", "composure", "concentration", "decisions", "determination", "flair", "leadership", "off_the_ball", "positioning", "teamwork", "vision", "work_rate"][..]),
                ("physical", &["acceleration", "agility", "balance", "jumping_reach", "natural_fitness", "pace", "stamina", "strength"][..]),
                ("goalkeeping", &["aerial_reach", "command_of_area", "communication", "eccentricity", "handling", "kicking", "one_on_ones", "punching", "reflexes", "rushing_out", "throwing"][..]),
                ("hidden", &["adaptability", "ambition", "controversy", "loyalty", "pressure", "professionalism", "sportsmanship", "temperament"][..]),
            ] {
                for name in names {
                    let value = if category == "goalkeeping" && i % 11 != 0 { 1 } else { (ability + u8::from(name.len() % 3 == 0)).min(20) };
                    values.push((format!("attributes.{category}.{name}"), FieldValue::U8(value)));
                }
            }
            for (position, threshold) in ["goalkeeper", "left_back", "centre_back", "right_back", "wing_back_left", "wing_back_right", "defensive_midfield", "left_midfield", "central_midfield", "right_midfield", "attacking_midfield_left", "attacking_midfield_centre", "attacking_midfield_right", "striker"].iter().enumerate() {
                let familiarity = if (i as usize + position) % 7 == 0 { 17 } else { 2 };
                values.push((format!("position.{threshold}"), FieldValue::U8(familiarity)));
            }
            entities.insert(id, Entity { id, kind: EntityKind::Player, name: format!("Demo Player {:03} ({club_name})", i + 1), fields: fields(values) });
        }
        for i in 0..45u32 {
            let id = EntityId(2_000 + i);
            let club_id = clubs[i as usize % clubs.len()].0;
            entities.insert(id, Entity { id, kind: EntityKind::Staff, name: format!("Demo Staff {:02}", i + 1), fields: fields([
                ("club_id", FieldValue::I32(club_id as i32)),
                ("attributes.coaching", FieldValue::U8(8 + (i % 13) as u8)),
                ("attributes.tactical", FieldValue::U8(8 + ((i + 2) % 13) as u8)),
                ("attributes.working_with_youngsters", FieldValue::U8(8 + ((i + 3) % 13) as u8)),
                ("attributes.judging_ability", FieldValue::U8(8 + ((i + 4) % 13) as u8)),
                ("attributes.judging_potential", FieldValue::U8(8 + ((i + 5) % 13) as u8)),
                ("attributes.man_management", FieldValue::U8(8 + ((i + 6) % 13) as u8)),
                ("attributes.motivating", FieldValue::U8(8 + ((i + 7) % 13) as u8)),
                ("attributes.discipline", FieldValue::U8(8 + ((i + 8) % 13) as u8)),
                ("attributes.adaptability", FieldValue::U8(8 + ((i + 9) % 13) as u8)),
                ("role", FieldValue::String(if i % 3 == 0 { "Manager" } else if i % 3 == 1 { "Coach" } else { "Scout" }.into())),
                ("contract.years_remaining", FieldValue::U8(1 + (i % 4) as u8)),
            ]) });
        }
        Self { entities: RwLock::new(entities) }
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let entities = self.entities.read().expect("mock lock poisoned");
        (count_kind(&entities, EntityKind::Club), count_kind(&entities, EntityKind::Player), count_kind(&entities, EntityKind::Staff))
    }
}

fn fields<K: Into<String>>(items: impl IntoIterator<Item = (K, FieldValue)>) -> BTreeMap<FieldPath, FieldValue> {
    items.into_iter().map(|(k, v)| (FieldPath::from(k.into()), v)).collect()
}

fn count_kind(entities: &BTreeMap<EntityId, Entity>, kind: EntityKind) -> usize {
    entities.values().filter(|entity| entity.kind == kind).count()
}

impl GameBackend for MockFm26Backend {
    fn mode(&self) -> BackendMode { BackendMode::Demo }
    fn attachment(&self) -> Option<AttachmentInfo> { None }
    fn diagnostics(&self) -> Vec<Diagnostic> { vec![Diagnostic { severity: "info".into(), message: "Deterministic FM26 demo data is active; no game process is attached.".into(), remediation: None }] }
    fn list_entities(&self, kind: EntityKind) -> Result<Vec<Entity>, BackendError> {
        Ok(self.entities.read().map_err(|e| BackendError::Other(e.to_string()))?.values().filter(|e| e.kind == kind).cloned().collect())
    }
    fn entity_count(&self, kind: EntityKind) -> usize {
        self.entities.read().map(|entities| count_kind(&entities, kind)).unwrap_or(0)
    }
    fn get_entity(&self, id: EntityId) -> Result<Entity, BackendError> {
        self.entities.read().map_err(|e| BackendError::Other(e.to_string()))?.get(&id).cloned().ok_or(BackendError::NotFound(id))
    }
    fn read_fields(&self, id: EntityId, requested: &[FieldPath]) -> Result<BTreeMap<FieldPath, FieldValue>, BackendError> {
        let entity = self.get_entity(id)?;
        requested.iter().map(|path| entity.fields.get(path).cloned().map(|value| (path.clone(), value)).ok_or_else(|| BackendError::FieldNotFound(path.clone()))).collect()
    }
    fn apply_changes(&self, id: EntityId, expected: &BTreeMap<FieldPath, FieldValue>, changes: &BTreeMap<FieldPath, FieldValue>) -> Result<(), BackendError> {
        self.apply_batch(&[(id, (expected.clone(), changes.clone()))].into())
    }
    fn apply_batch(&self, changes: &BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)>) -> Result<(), BackendError> {
        let mut entities = self.entities.write().map_err(|e| BackendError::Other(e.to_string()))?;
        for (id, (expected, updated)) in changes {
            let entity = entities.get(id).ok_or(BackendError::NotFound(*id))?;
            for (path, expected_value) in expected {
                if entity.fields.get(path) != Some(expected_value) { return Err(BackendError::VerificationFailed(path.clone())); }
            }
            for path in updated.keys() {
                if !entity.fields.contains_key(path) { return Err(BackendError::FieldNotFound(path.clone())); }
            }
        }
        for (id, (_, updated)) in changes {
            let entity = entities.get_mut(id).ok_or(BackendError::NotFound(*id))?;
            for (path, value) in updated { entity.fields.insert(path.clone(), value.clone()); }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        freeze::{FreezeManager, FreezeRule},
        journal::{EditJournal, FieldChange, JournalBatch},
        model::attr_20_fields,
    };

    #[test]
    fn deterministic_seed_counts_and_atomic_verification() {
        let backend = MockFm26Backend::new();
        assert_eq!(backend.counts(), (12, 180, 45));
        assert_eq!(backend.entity_count(EntityKind::Player), 180);
        assert_eq!(backend.entity_count(EntityKind::Club), 12);
        assert_eq!(backend.entity_count(EntityKind::Staff), 45);
        assert!(backend.get_entity(EntityId(1_000)).unwrap().fields.len() > 50);
        let id = EntityId(1_000);
        let path = FieldPath::from("attributes.ca");
        let original = backend.read_fields(id, std::slice::from_ref(&path)).unwrap();
        let mut wrong = original.clone();
        wrong.insert(path.clone(), FieldValue::U8(20));
        assert!(backend.apply_changes(id, &wrong, &original).is_err());
        assert_eq!(backend.read_fields(id, &[path]).unwrap(), original);
    }

    #[test]
    fn batch_verifies_every_entity_before_applying_any_change() {
        let backend = MockFm26Backend::new();
        let path = FieldPath::from("attributes.ca");
        let first = backend.read_fields(EntityId(1_000), std::slice::from_ref(&path)).unwrap();
        let second = backend.read_fields(EntityId(1_001), std::slice::from_ref(&path)).unwrap();
        let mut wrong = second.clone();
        wrong.insert(path.clone(), FieldValue::U8(0));
        let batch = [
            (EntityId(1_000), (first.clone(), [(path.clone(), FieldValue::U8(100))].into())),
            (EntityId(1_001), (wrong, [(path.clone(), FieldValue::U8(100))].into())),
        ].into();
        assert!(backend.apply_batch(&batch).is_err());
        assert_eq!(backend.read_fields(EntityId(1_000), &[path.clone()]).unwrap(), first);
        assert_eq!(backend.read_fields(EntityId(1_001), &[path]).unwrap(), second);
    }

    #[test]
    fn all_attribute_preset_freeze_undo_and_reapply_stay_in_sync() {
        let backend = MockFm26Backend::new();
        let id = EntityId(1_000);
        let mut journal = EditJournal::default();
        let mut freezes = FreezeManager::default();

        let set_all = |target: u8, backend: &MockFm26Backend, journal: &mut EditJournal, freezes: &mut FreezeManager| {
            let entity = backend.get_entity(id).unwrap();
            let mut expected = BTreeMap::new();
            let mut changes = BTreeMap::new();
            let mut journal_changes = Vec::new();
            for (field, old) in attr_20_fields(&entity, false) {
                let new = old.with_numeric(f64::from(target)).unwrap();
                if old != new {
                    expected.insert(field.clone(), old.clone());
                    changes.insert(field.clone(), new.clone());
                    journal_changes.push(FieldChange { entity_id: id, field, before: old, after: new });
                }
            }
            let transaction = [(id, (expected, changes))].into();
            backend.apply_batch(&transaction).unwrap();
            freezes.sync_frozen_values(id, &transaction[&id].1);
            if !journal_changes.is_empty() {
                journal.push(JournalBatch::new(format!("ALL {target}"), journal_changes));
            }
        };

        set_all(15, &backend, &mut journal, &mut freezes);
        let entity = backend.get_entity(id).unwrap();
        let mut freeze_targets = attr_20_fields(&entity, false);
        for field in ["attributes.ca", "attributes.pa"] {
            let path = FieldPath::from(field);
            if let Some(value) = entity.fields.get(&path) {
                freeze_targets.push((path, value.clone()));
            }
        }
        for (field, value) in freeze_targets {
            freezes.add(FreezeRule::for_entity(&entity, field, value));
        }

        let preset = journal.undo_batch().unwrap();
        let mut expected = BTreeMap::new();
        let mut changes = BTreeMap::new();
        for change in &preset.changes {
            expected.insert(change.field.clone(), change.after.clone());
            changes.insert(change.field.clone(), change.before.clone());
        }
        backend.apply_batch(&[(id, (expected, changes.clone()))].into()).unwrap();
        freezes.sync_frozen_values(id, &changes);
        let undone = backend.get_entity(id).unwrap();
        for rule in freezes.rules.iter().filter(|rule| rule.entity_id == id) {
            assert_eq!(undone.fields.get(&rule.field), Some(&rule.value));
        }

        set_all(20, &backend, &mut journal, &mut freezes);
        let boosted = backend.get_entity(id).unwrap();
        for (field, value) in attr_20_fields(&boosted, false) {
            assert_eq!(value.as_f64(), Some(20.0));
            assert_eq!(freezes.rules.iter().find(|rule| rule.entity_id == id && rule.field == field).map(|rule| &rule.value), Some(&value));
            assert!(freezes.drifted(id, &field, &value).is_none());
        }
    }

    #[test]
    fn enforce_freezes_restores_drifted_entities_independently() {
        let backend = MockFm26Backend::new();
        let players = backend.list_entities(EntityKind::Player).unwrap();
        let p1 = players[0].clone();
        let p2 = players[1].clone();
        let fin = FieldPath::from("attributes.technical.finishing");
        let foot = FieldPath::from("footedness.left");

        let mut tx = BTreeMap::new();
        for p in [&p1, &p2] {
            tx.insert(
                p.id,
                (
                    [
                        (fin.clone(), p.fields[&fin].clone()),
                        (foot.clone(), p.fields[&foot].clone()),
                    ].into(),
                    [(fin.clone(), FieldValue::U8(20)), (foot.clone(), FieldValue::U8(20))].into(),
                ),
            );
        }
        backend.apply_batch(&tx).unwrap();

        let rules = vec![
            FreezeRule::for_entity(&p1, fin.clone(), FieldValue::U8(20)),
            FreezeRule::for_entity(&p1, foot.clone(), FieldValue::U8(20)),
            // Bogus ID must not abort restoring other frozen entities:
            FreezeRule::new(EntityId(0xDEAD_BEEF), fin.clone(), FieldValue::U8(20)),
            FreezeRule::for_entity(&p2, fin.clone(), FieldValue::U8(20)),
        ];

        // Simulate in-game CA rebalancing lowering attributes to 16
        let mut drift_tx = BTreeMap::new();
        drift_tx.insert(
            p1.id,
            (
                BTreeMap::new(),
                [(fin.clone(), FieldValue::U8(16)), (foot.clone(), FieldValue::U8(16))].into(),
            ),
        );
        drift_tx.insert(p2.id, (BTreeMap::new(), [(fin.clone(), FieldValue::U8(16))].into()));
        backend.apply_batch(&drift_tx).unwrap();

        let restored = backend.enforce_freezes(&rules);
        assert_eq!(restored, 2);
        assert_eq!(backend.get_entity(p1.id).unwrap().fields.get(&fin), Some(&FieldValue::U8(20)));
        assert_eq!(backend.get_entity(p1.id).unwrap().fields.get(&foot), Some(&FieldValue::U8(20)));
        assert_eq!(backend.get_entity(p2.id).unwrap().fields.get(&fin), Some(&FieldValue::U8(20)));
    }
}
