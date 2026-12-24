use crate::model::{Entity, FieldValue};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Filter {
    And { filters: Vec<Filter> },
    Or { filters: Vec<Filter> },
    Not { filter: Box<Filter> },
    NameContains { value: String },
    ClubId { value: u32 },
    Nationality { value: String },
    NumericRange { field: String, min: Option<f64>, max: Option<f64> },
    PaCaGap { min: i32 },
    PositionAtLeast { field: String, threshold: u8 },
    BooleanField { field: String, value: bool },
}

impl Filter {
    pub fn matches(&self, entity: &Entity) -> bool {
        match self {
            Self::And { filters } => filters.iter().all(|f| f.matches(entity)),
            Self::Or { filters } => filters.iter().any(|f| f.matches(entity)),
            Self::Not { filter } => !filter.matches(entity),
            Self::NameContains { value } => entity.name.to_lowercase().contains(&value.to_lowercase()),
            Self::ClubId { value } => entity.field("club_id").and_then(FieldValue::as_f64) == Some(f64::from(*value)),
            Self::Nationality { value } => entity.field("nationality").is_some_and(|v| matches!(v, FieldValue::String(s) if s.eq_ignore_ascii_case(value))),
            Self::NumericRange { field, min, max } => entity.field(field).and_then(FieldValue::as_f64).is_some_and(|v| min.is_none_or(|n| v >= n) && max.is_none_or(|n| v <= n)),
            Self::PaCaGap { min } => match (entity.field("attributes.pa").and_then(FieldValue::as_f64), entity.field("attributes.ca").and_then(FieldValue::as_f64)) {
                (Some(pa), Some(ca)) => pa - ca >= f64::from(*min),
                _ => false,
            },
            Self::PositionAtLeast { field, threshold } => entity.field(field).and_then(FieldValue::as_f64).is_some_and(|v| v >= f64::from(*threshold)),
            Self::BooleanField { field, value } => entity.field(field) == Some(&FieldValue::Bool(*value)),
        }
    }

    pub fn to_toml(&self) -> Result<String, toml::ser::Error> { toml::to_string_pretty(self) }
    pub fn from_toml(input: &str) -> Result<Self, toml::de::Error> { toml::from_str(input) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn filter_boolean_composition_round_trips() {
        let filter = Filter::And { filters: vec![
            Filter::NameContains { value: "demo".into() },
            Filter::Or { filters: vec![Filter::PaCaGap { min: 4 }, Filter::BooleanField { field: "status.injured".into(), value: true }] },
        ] };
        assert_eq!(Filter::from_toml(&filter.to_toml().unwrap()).unwrap(), filter);
    }
}
