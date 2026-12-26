use crate::{
    bulk::{BulkDiffEntry, BulkDiffPreview, DiffStatus},
    model::{numeric_bounds, Entity, EntityKind, FieldPath, FieldValue},
};
use serde::{Deserialize, Serialize};
use std::{fs, path::PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateMode { Set, Floor, Cap, Delta, Percent }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TemplateRule {
    pub field: FieldPath,
    pub mode: TemplateMode,
    pub value: FieldValue,
    #[serde(default)]
    pub position_filter: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EditTemplate {
    pub name: String,
    pub kind: EntityKind,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub variables: Vec<String>,
    pub rules: Vec<TemplateRule>,
}

impl EditTemplate {
    pub fn to_toml(&self) -> Result<String, toml::ser::Error> { toml::to_string_pretty(self) }
    pub fn from_toml(input: &str) -> Result<Self, toml::de::Error> { toml::from_str(input) }
    pub fn to_json(&self) -> Result<String, serde_json::Error> { serde_json::to_string_pretty(self) }
    pub fn from_json(input: &str) -> Result<Self, serde_json::Error> { serde_json::from_str(input) }

    pub fn apply_to(&self, entity: &Entity, vars: &[(&str, &str)]) -> Vec<(FieldPath, FieldValue)> {
        if entity.kind != self.kind {
            return Vec::new();
        }
        self.rules
            .iter()
            .filter_map(|rule| match evaluate_rule(entity, rule, vars) {
                RuleEval::Applied { new, .. } => Some((rule.field.clone(), new)),
                RuleEval::FilteredOut | RuleEval::Missing | RuleEval::Incompatible(_) => None,
            })
            .collect()
    }

    pub fn preview(&self, entities: &[Entity], vars: &[(&str, &str)]) -> BulkDiffPreview {
        let mut preview = BulkDiffPreview::default();
        for entity in entities {
            if entity.kind != self.kind {
                continue;
            }
            for rule in &self.rules {
                match evaluate_rule(entity, rule, vars) {
                    RuleEval::FilteredOut => {}
                    RuleEval::Missing => {
                        preview.warnings.push(format!("{}: missing {}", entity.name, rule.field));
                        preview.entries.push(BulkDiffEntry {
                            entity_id: entity.id,
                            entity_name: entity.name.clone(),
                            field: rule.field.clone(),
                            old: None,
                            new: None,
                            status: DiffStatus::Skipped,
                            warning: Some("field is absent".into()),
                        });
                    }
                    RuleEval::Incompatible(old) => {
                        preview.warnings.push(format!("{}: incompatible rule for {}", entity.name, rule.field));
                        preview.entries.push(BulkDiffEntry {
                            entity_id: entity.id,
                            entity_name: entity.name.clone(),
                            field: rule.field.clone(),
                            old: Some(old),
                            new: None,
                            status: DiffStatus::Skipped,
                            warning: Some("incompatible rule".into()),
                        });
                    }
                    RuleEval::Applied { old, new, clamped } => {
                        let status = if new == old {
                            DiffStatus::Unchanged
                        } else if clamped {
                            DiffStatus::Clamped
                        } else {
                            DiffStatus::Changed
                        };
                        preview.entries.push(BulkDiffEntry {
                            entity_id: entity.id,
                            entity_name: entity.name.clone(),
                            field: rule.field.clone(),
                            old: Some(old),
                            new: Some(new),
                            status,
                            warning: None,
                        });
                    }
                }
            }
        }
        preview
    }
}

pub fn user_templates_dir() -> Option<PathBuf> {
    dirs::config_dir().map(|p| p.join("fmeditor/templates"))
}

pub fn save_user_template(template: &EditTemplate) -> anyhow::Result<PathBuf> {
    let dir = user_templates_dir().ok_or_else(|| anyhow::anyhow!("no user config directory available"))?;
    let sub = match template.kind {
        EntityKind::Player => "player",
        EntityKind::Staff => "staff",
        EntityKind::Club => "club",
    };
    let target_dir = dir.join(sub);
    fs::create_dir_all(&target_dir)?;
    let slug: String = template
        .name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let path = target_dir.join(format!("{}.toml", slug.trim_matches('_')));
    fs::write(&path, template.to_toml()?)?;
    Ok(path)
}

pub fn load_user_templates() -> Vec<(PathBuf, EditTemplate)> {
    let Some(root) = user_templates_dir() else { return Vec::new(); };
    let mut loaded = Vec::new();
    for sub in ["player", "staff", "club", ""] {
        let dir = if sub.is_empty() { root.clone() } else { root.join(sub) };
        let Ok(entries) = fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(text) = fs::read_to_string(&path) else { continue };
            let parsed = match path.extension().and_then(|e| e.to_str()) {
                Some("toml") => EditTemplate::from_toml(&text).ok(),
                Some("json") => EditTemplate::from_json(&text).ok(),
                _ => None,
            };
            if let Some(tpl) = parsed {
                loaded.push((path, tpl));
            }
        }
    }
    loaded
}

enum RuleEval {
    FilteredOut,
    Missing,
    Incompatible(FieldValue),
    Applied {
        old: FieldValue,
        new: FieldValue,
        clamped: bool,
    },
}

/// Single source of truth for evaluating a template rule, shared by `apply_to` and `preview`
/// so previewed diffs and committed edits can never diverge.
fn evaluate_rule(entity: &Entity, rule: &TemplateRule, vars: &[(&str, &str)]) -> RuleEval {
    if let Some(position) = &rule.position_filter {
        if entity.field(position).and_then(FieldValue::as_f64).unwrap_or_default() < 10.0 {
            return RuleEval::FilteredOut;
        }
    }
    let Some(old) = entity.fields.get(&rule.field).cloned() else {
        return RuleEval::Missing;
    };
    let value = replace_variables(&rule.value, vars);
    let computed = match rule.mode {
        TemplateMode::Set if std::mem::discriminant(&old) == std::mem::discriminant(&value) => {
            if let (Some(number), Some((min, max))) = (value.as_f64(), numeric_bounds(&rule.field)) {
                let bounded = number.clamp(min, max);
                value.with_numeric(bounded).map(|v| (v, bounded != number))
            } else {
                Some((value, false))
            }
        }
        TemplateMode::Set if old.as_f64().is_some() => {
            value_number(&value).and_then(|raw| clamp_numeric(&rule.field, &old, raw))
        }
        TemplateMode::Set => None,
        TemplateMode::Floor => old
            .as_f64()
            .zip(value_number(&value))
            .and_then(|(c, v)| clamp_numeric(&rule.field, &old, v.max(c))),
        TemplateMode::Cap => old
            .as_f64()
            .zip(value_number(&value))
            .and_then(|(c, v)| clamp_numeric(&rule.field, &old, v.min(c))),
        TemplateMode::Delta => old
            .as_f64()
            .zip(value_number(&value))
            .and_then(|(c, v)| clamp_numeric(&rule.field, &old, c + v)),
        TemplateMode::Percent => old
            .as_f64()
            .zip(value_number(&value))
            .and_then(|(c, v)| clamp_numeric(&rule.field, &old, c * (1.0 + v / 100.0))),
    };
    match computed {
        Some((new, clamped)) => RuleEval::Applied { old, new, clamped },
        None => RuleEval::Incompatible(old),
    }
}

fn clamp_numeric(path: &FieldPath, current: &FieldValue, raw: f64) -> Option<(FieldValue, bool)> {
    let bounded = numeric_bounds(path).map_or(raw, |(min, max)| raw.clamp(min, max));
    current.with_numeric(bounded).map(|v| (v, bounded != raw))
}

fn replace_variables(value: &FieldValue, vars: &[(&str, &str)]) -> FieldValue {
    match value {
        FieldValue::String(text) => {
            let mut output = text.clone();
            for (name, replacement) in vars { output = output.replace(&format!("{{{{{name}}}}}"), replacement); }
            FieldValue::String(output)
        }
        _ => value.clone(),
    }
}

fn value_number(value: &FieldValue) -> Option<f64> {
    value.as_f64().or_else(|| match value { FieldValue::String(value) => value.parse().ok(), _ => None })
}

pub fn capture_template_from_entity(entity: &Entity, fields: &[FieldPath], name: impl Into<String>) -> EditTemplate {
    EditTemplate {
        name: name.into(),
        kind: entity.kind,
        description: format!("Captured from {}", entity.name),
        variables: Vec::new(),
        rules: fields.iter().filter_map(|path| entity.fields.get(path).map(|value| TemplateRule {
            field: path.clone(), mode: TemplateMode::Set, value: value.clone(), position_filter: None,
        })).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EntityId, EntityKind};

    #[test]
    fn template_substitutes_strings_and_adjusts_numeric_fields() {
        let entity = Entity { id: EntityId(3), kind: EntityKind::Player, name: "Test".into(), fields: [
            (FieldPath::from("a"), FieldValue::U8(10)),
            (FieldPath::from("note"), FieldValue::String("before".into())),
        ].into() };
        let template = EditTemplate { name: "test".into(), kind: EntityKind::Player, description: String::new(), variables: vec![], rules: vec![
            TemplateRule { field: FieldPath::from("a"), mode: TemplateMode::Percent, value: FieldValue::F32(20.0), position_filter: None },
            TemplateRule { field: FieldPath::from("note"), mode: TemplateMode::Set, value: FieldValue::String("{{year}}".into()), position_filter: None },
        ] };
        let result = template.apply_to(&entity, &[("year", "2026")]);
        assert_eq!(result[0].1, FieldValue::U8(12));
        assert_eq!(result[1].1, FieldValue::String("2026".into()));
    }

    #[test]
    fn apply_and_preview_match_across_all_modes_and_position_filters() {
        let player = Entity {
            id: EntityId(9),
            kind: EntityKind::Player,
            name: "Consistency".into(),
            fields: [
                (FieldPath::from("attributes.technical.finishing"), FieldValue::U8(16)),
                (FieldPath::from("attributes.mental.composure"), FieldValue::U8(18)),
                (FieldPath::from("attributes.physical.pace"), FieldValue::U8(10)),
                (FieldPath::from("attributes.hidden.controversy"), FieldValue::U8(14)),
                (FieldPath::from("position.striker"), FieldValue::U8(5)),
                (FieldPath::from("position.centre_back"), FieldValue::U8(18)),
            ]
            .into(),
        };
        let tpl = EditTemplate {
            name: "All modes".into(),
            kind: EntityKind::Player,
            description: String::new(),
            variables: vec![],
            rules: vec![
                TemplateRule { field: FieldPath::from("attributes.technical.finishing"), mode: TemplateMode::Delta, value: FieldValue::U8(10), position_filter: None },
                TemplateRule { field: FieldPath::from("attributes.mental.composure"), mode: TemplateMode::Floor, value: FieldValue::U8(15), position_filter: None },
                TemplateRule { field: FieldPath::from("attributes.physical.pace"), mode: TemplateMode::Percent, value: FieldValue::F32(50.0), position_filter: None },
                TemplateRule { field: FieldPath::from("attributes.hidden.controversy"), mode: TemplateMode::Cap, value: FieldValue::U8(6), position_filter: None },
                TemplateRule { field: FieldPath::from("attributes.technical.heading"), mode: TemplateMode::Set, value: FieldValue::U8(15), position_filter: None },
                TemplateRule { field: FieldPath::from("attributes.technical.dribbling"), mode: TemplateMode::Set, value: FieldValue::U8(20), position_filter: Some("position.striker".into()) },
            ],
        };
        let applied = tpl.apply_to(&player, &[]);
        let preview = tpl.preview(&[player.clone()], &[]);
        let preview_applied: Vec<_> = preview
            .entries
            .iter()
            .filter_map(|e| e.new.clone().map(|v| (e.field.clone(), v)))
            .collect();
        assert_eq!(applied, preview_applied);
        assert!(preview.entries.iter().any(|e| e.field.as_str() == "attributes.technical.finishing" && e.status == DiffStatus::Clamped && e.new == Some(FieldValue::U8(20))));
        assert!(preview.entries.iter().any(|e| e.field.as_str() == "attributes.mental.composure" && e.status == DiffStatus::Unchanged));
        assert!(preview.entries.iter().any(|e| e.field.as_str() == "attributes.technical.heading" && e.status == DiffStatus::Skipped));
        assert!(!preview.entries.iter().any(|e| e.field.as_str() == "attributes.technical.dribbling"));

        let captured = capture_template_from_entity(&player, &[FieldPath::from("attributes.technical.finishing")], "Cap");
        assert!(captured.variables.is_empty());
    }

    #[test]
    fn bundled_templates_follow_the_documented_schema() {
        for source in [
            include_str!("../../../templates/player/goat.toml"),
            include_str!("../../../templates/player/maldini.toml"),
            include_str!("../../../templates/player/middleclass.toml"),
            include_str!("../../../templates/player/wonderkid_booster.toml"),
            include_str!("../../../templates/player/elite_striker.toml"),
            include_str!("../../../templates/player/match_ready_heal.toml"),
            include_str!("../../../templates/staff/cruyff.toml"),
            include_str!("../../../templates/staff/world_class_coach.toml"),
            include_str!("../../../templates/club/tycoon_takeover.toml"),
            include_str!("../../../templates/club/youth_academy_max.toml"),
        ] {
            let template = EditTemplate::from_toml(source).unwrap();
            assert!(!template.rules.is_empty());
            if template.kind == EntityKind::Player {
                let controversy = template
                    .rules
                    .iter()
                    .find(|r| r.field.as_str() == "attributes.hidden.controversy")
                    .and_then(|r| r.value.as_f64())
                    .unwrap_or(99.0);
                let temperament = template
                    .rules
                    .iter()
                    .find(|r| r.field.as_str() == "attributes.hidden.temperament")
                    .and_then(|r| r.value.as_f64())
                    .unwrap_or(0.0);
                assert!(controversy <= 6.0, "{}: controversy {controversy} too high", template.name);
                assert_eq!(temperament, 12.0, "{}: temperament must be 12", template.name);
            }
        }
    }

    #[test]
    fn numeric_template_variables_are_resolved_and_bounded() {
        let entity = Entity {
            id: EntityId(4),
            kind: EntityKind::Player,
            name: "Young player".into(),
            fields: [(FieldPath::from("attributes.technical.finishing"), FieldValue::U8(18))].into(),
        };
        let template = EditTemplate {
            name: "amount".into(),
            kind: EntityKind::Player,
            description: String::new(),
            variables: vec!["amount".into()],
            rules: vec![TemplateRule {
                field: FieldPath::from("attributes.technical.finishing"),
                mode: TemplateMode::Delta,
                value: FieldValue::String("{{amount}}".into()),
                position_filter: None,
            }],
        };
        assert_eq!(template.apply_to(&entity, &[("amount", "10")])[0].1, FieldValue::U8(20));
        assert_eq!(EditTemplate::from_json(&template.to_json().unwrap()).unwrap(), template);
    }
}
