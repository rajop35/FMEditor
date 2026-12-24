use crate::model::{numeric_bounds, Entity, EntityKind, FieldPath, FieldValue};
use serde::{Deserialize, Serialize};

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
        if entity.kind != self.kind { return Vec::new(); }
        self.rules.iter().filter_map(|rule| {
            if let Some(position) = &rule.position_filter {
                if entity.field(position).and_then(FieldValue::as_f64).unwrap_or_default() <= 0.0 { return None; }
            }
            let current = entity.fields.get(&rule.field)?;
            let value = replace_variables(&rule.value, vars);
            let next = match rule.mode {
                TemplateMode::Set if std::mem::discriminant(current) == std::mem::discriminant(&value) => {
                    if let (Some(number), Some((min, max))) = (value.as_f64(), numeric_bounds(&rule.field)) {
                        let bounded = number.clamp(min, max);
                        value.with_numeric(bounded)?
                    } else { value }
                }
                TemplateMode::Set if current.as_f64().is_some() => numeric(&rule.field, current, value_number(&value)?)?,
                TemplateMode::Set => return None,
                TemplateMode::Floor => numeric(&rule.field, current, value_number(&value)?.max(current.as_f64()?))?,
                TemplateMode::Cap => numeric(&rule.field, current, value_number(&value)?.min(current.as_f64()?))?,
                TemplateMode::Delta => numeric(&rule.field, current, current.as_f64()? + value_number(&value)?)?,
                TemplateMode::Percent => numeric(&rule.field, current, current.as_f64()? * (1.0 + value_number(&value)? / 100.0))?,
            };
            Some((rule.field.clone(), next))
        }).collect()
    }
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

fn numeric(path: &FieldPath, current: &FieldValue, value: f64) -> Option<FieldValue> {
    let value = numeric_bounds(path).map_or(value, |(min, max)| value.clamp(min, max));
    current.with_numeric(value)
}

pub fn capture_template_from_entity(entity: &Entity, fields: &[FieldPath], name: impl Into<String>) -> EditTemplate {
    EditTemplate {
        name: name.into(),
        kind: entity.kind,
        description: format!("Captured from {}", entity.name),
        variables: vec!["amount".into(), "club_id".into(), "year".into()],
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
    fn bundled_templates_follow_the_documented_schema() {
        for source in [
            include_str!("../../../templates/player/wonderkid_booster.toml"),
            include_str!("../../../templates/player/elite_striker.toml"),
            include_str!("../../../templates/player/match_ready_heal.toml"),
            include_str!("../../../templates/staff/world_class_coach.toml"),
            include_str!("../../../templates/club/tycoon_takeover.toml"),
            include_str!("../../../templates/club/youth_academy_max.toml"),
        ] {
            let template = EditTemplate::from_toml(source).unwrap();
            assert!(!template.rules.is_empty());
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
