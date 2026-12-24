use super::EntityKind;
use serde::{Deserialize, Serialize};
use std::{fmt, str::FromStr};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FieldPath(pub String);

impl From<&str> for FieldPath {
    fn from(value: &str) -> Self {
        Self(value.to_owned())
    }
}

impl fmt::Display for FieldPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum FieldValue {
    U8(u8),
    I16(i16),
    I32(i32),
    I64(i64),
    U64(u64),
    F32(f32),
    Bool(bool),
    String(String),
    Rgb { r: u8, g: u8, b: u8 },
    Flags(u64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldMetadata {
    pub path: FieldPath,
    pub label: String,
    pub category: String,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub unit: Option<String>,
}

impl FieldValue {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::U8(v) => Some(f64::from(*v)),
            Self::I16(v) => Some(f64::from(*v)),
            Self::I32(v) => Some(f64::from(*v)),
            Self::I64(v) => Some(*v as f64),
            Self::U64(v) | Self::Flags(v) => Some(*v as f64),
            Self::F32(v) => Some(f64::from(*v)),
            _ => None,
        }
    }

    pub fn with_numeric(&self, value: f64) -> Option<Self> {
        if !value.is_finite() {
            return None;
        }
        Some(match self {
            Self::U8(_) if (0.0..=u8::MAX as f64).contains(&value) => Self::U8(value.round() as u8),
            Self::I16(_) if (i16::MIN as f64..=i16::MAX as f64).contains(&value) => Self::I16(value.round() as i16),
            Self::I32(_) if (i32::MIN as f64..=i32::MAX as f64).contains(&value) => Self::I32(value.round() as i32),
            Self::I64(_) if (i64::MIN as f64..=i64::MAX as f64).contains(&value) => Self::I64(value.round() as i64),
            Self::U64(_) if (0.0..=u64::MAX as f64).contains(&value) => Self::U64(value.round() as u64),
            Self::Flags(_) if (0.0..=u64::MAX as f64).contains(&value) => Self::Flags(value.round() as u64),
            Self::F32(_) if value.abs() <= f32::MAX as f64 => Self::F32(value as f32),
            _ => return None,
        })
    }
}

pub fn numeric_bounds(path: &FieldPath) -> Option<(f64, f64)> {
    let path = path.0.as_str();
    if matches!(path, "attributes.ca" | "attributes.pa" | "attributes.rca") {
        Some((1.0, 200.0))
    } else if path == "reputation" {
        Some((1.0, 10000.0))
    } else if path.starts_with("position.")
        || (path.starts_with("attributes.") && !matches!(path, "attributes.ca" | "attributes.pa" | "attributes.rca"))
    {
        Some((1.0, 20.0))
    } else {
        match path {
            "condition.morale" | "condition.fitness" | "condition.sharpness" => Some((1.0, 100.0)),
            "contract.years_remaining" => Some((0.0, 99.0)),
            _ => None,
        }
    }
}

pub fn field_catalog(kind: EntityKind) -> Vec<FieldMetadata> {
    let mut fields = Vec::new();
    let mut add = |path: &str, category: &str, min: Option<f64>, max: Option<f64>, unit: Option<&str>| {
        fields.push(FieldMetadata {
            path: FieldPath(path.to_owned()),
            label: path.rsplit('.').next().unwrap_or(path).replace('_', " "),
            category: category.to_owned(),
            min,
            max,
            unit: unit.map(str::to_owned),
        });
    };
    match kind {
        EntityKind::Player => {
            for path in ["attributes.ca", "attributes.pa", "attributes.rca"] {
                add(path, "Ability", Some(1.0), Some(200.0), None);
            }
            let categories: [(&str, &[&str]); 5] = [
                ("technical", &["corners", "crossing", "dribbling", "finishing", "first_touch", "free_kicks", "heading", "long_shots", "long_throws", "marking", "passing", "penalty_taking", "tackling", "technique", "versatility"]),
                ("mental", &["aggression", "anticipation", "bravery", "composure", "concentration", "decisions", "determination", "flair", "leadership", "off_the_ball", "positioning", "teamwork", "vision", "work_rate"]),
                ("physical", &["acceleration", "agility", "balance", "jumping_reach", "natural_fitness", "pace", "stamina", "strength"]),
                ("goalkeeping", &["aerial_reach", "command_of_area", "communication", "eccentricity", "handling", "kicking", "one_on_ones", "punching", "reflexes", "rushing_out", "throwing"]),
                ("hidden", &["adaptability", "ambition", "controversy", "loyalty", "pressure", "professionalism", "sportsmanship", "temperament"]),
            ];
            for (category, names) in categories {
                for name in names { add(&format!("attributes.{category}.{name}"), category, Some(1.0), Some(20.0), None); }
            }
            for name in ["goalkeeper", "left_back", "centre_back", "right_back", "wing_back_left", "wing_back_right", "defensive_midfield", "left_midfield", "central_midfield", "right_midfield", "attacking_midfield_left", "attacking_midfield_centre", "attacking_midfield_right", "striker"] {
                add(&format!("position.{name}"), "Positions", Some(1.0), Some(20.0), None);
            }
            for path in ["condition.morale", "condition.fitness", "condition.sharpness"] { add(path, "Condition", Some(1.0), Some(100.0), None); }
            add("contract.years_remaining", "Contract", Some(0.0), Some(99.0), None);
            for path in ["status.injured", "status.banned", "status.unhappy", "status.on_loan", "status.expiring"] { add(path, "Status", None, None, None); }
            for path in ["injury.days_remaining", "ban.matches_remaining", "contract.wage", "contract.release_clause"] { add(path, "Contract & status", None, None, None); }
            for path in ["footedness.left", "footedness.right"] { add(path, "Footedness", Some(1.0), Some(20.0), None); }
            add("traits", "Traits", None, None, None);
            add("nationality", "Identity", None, None, None);
        }
        EntityKind::Staff => {
            for path in ["attributes.coaching", "attributes.tactical", "attributes.mental", "attributes.working_with_youngsters", "attributes.judging_ability", "attributes.judging_potential", "attributes.man_management", "attributes.motivating", "attributes.discipline", "attributes.adaptability", "attributes.scouting", "attributes.sports_science", "attributes.goalkeeping_coaching", "attributes.defending_coaching", "attributes.attacking_coaching", "attributes.fitness_coaching"] {
                add(path, "Staff attributes", Some(1.0), Some(20.0), None);
            }
            for path in ["roles.manager", "roles.coach", "roles.scout", "roles.medical"] { add(path, "Staff roles", None, None, None); }
            add("role", "Roles", None, None, None);
            add("contract.years_remaining", "Contract", Some(0.0), Some(99.0), None);
        }
        EntityKind::Club => {
            add("reputation", "Overview", Some(1.0), Some(10000.0), None);
            for path in ["finances.balance", "finances.transfer_budget", "finances.wage_budget", "finances.ffp_limit", "finances.ffp_spend"] { add(path, "Finances", None, None, Some("currency")); }
            add("finances.sugar_daddy", "Finances", None, None, None);
            for path in ["facilities.training", "facilities.youth", "facilities.medical", "facilities.recruitment"] { add(path, "Facilities", Some(1.0), Some(20.0), None); }
            add("stadium.capacity", "Stadium", Some(0.0), None, Some("seats"));
            for path in ["kits.home", "kits.away", "kits.third"] { add(path, "Kits", None, None, None); }
        }
    }
    fields
}

impl FromStr for FieldPath {
    type Err = &'static str;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if value.is_empty() || value.split('.').any(str::is_empty) {
            Err("field paths must contain non-empty dot-separated components")
        } else {
            Ok(Self(value.to_owned()))
        }

    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_catalog_covers_fourteen_positions_and_attribute_ranges() {
        let catalog = field_catalog(EntityKind::Player);
        assert_eq!(catalog.iter().filter(|field| field.category == "Positions").count(), 14);
        assert_eq!(numeric_bounds(&FieldPath::from("attributes.pa")), Some((1.0, 200.0)));
        assert!(catalog.iter().any(|field| field.path.0 == "attributes.pa" && field.max == Some(200.0)));
        assert_eq!(numeric_bounds(&FieldPath::from("attributes.technical.finishing")), Some((1.0, 20.0)));
    }
}
