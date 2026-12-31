use super::{Entity, EntityKind};
use serde::{Deserialize, Serialize};
use std::{
    borrow::{Borrow, Cow},
    collections::HashSet,
    fmt,
    str::FromStr,
    sync::{OnceLock, RwLock},
};

/// Returns a globally interned `'static` string slice for a field path.
/// FMEditor only has ~120 unique field paths across all entities, so interning
/// them once eliminates millions of duplicate heap `String` allocations.
pub fn intern_field_name(value: &str) -> &'static str {
    static INTERNER: OnceLock<RwLock<HashSet<&'static str>>> = OnceLock::new();
    let lock = INTERNER.get_or_init(|| RwLock::new(HashSet::with_capacity(256)));
    if let Ok(guard) = lock.read() {
        if let Some(&existing) = guard.get(value) {
            return existing;
        }
    }
    let leaked: &'static str = Box::leak(value.to_owned().into_boxed_str());
    if let Ok(mut guard) = lock.write() {
        if let Some(&existing) = guard.get(value) {
            return existing;
        }
        guard.insert(leaked);
    }
    leaked
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct FieldPath(pub Cow<'static, str>);

impl FieldPath {
    #[inline]
    pub const fn from_static(value: &'static str) -> Self {
        Self(Cow::Borrowed(value))
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        self.0.as_ref()
    }
}

impl Borrow<str> for FieldPath {
    #[inline]
    fn borrow(&self) -> &str {
        self.0.as_ref()
    }
}

impl From<&str> for FieldPath {
    #[inline]
    fn from(value: &str) -> Self {
        Self(Cow::Borrowed(intern_field_name(value)))
    }
}

impl From<String> for FieldPath {
    #[inline]
    fn from(value: String) -> Self {
        Self(Cow::Borrowed(intern_field_name(&value)))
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

    pub fn format_short(&self) -> String {
        match self {
            Self::U8(v) => v.to_string(),
            Self::I16(v) => v.to_string(),
            Self::I32(v) => v.to_string(),
            Self::I64(v) => {
                if v.abs() >= 1_000_000 {
                    format!("{:.1}M", *v as f64 / 1_000_000.0)
                } else if v.abs() >= 1_000 {
                    format!("{:.1}K", *v as f64 / 1_000.0)
                } else {
                    v.to_string()
                }
            }
            Self::U64(v) => v.to_string(),
            Self::F32(v) => format!("{v:.2}"),
            Self::Bool(b) => if *b { "YES".into() } else { "NO".into() },
            Self::String(s) => if s.is_empty() { "—".into() } else { s.clone() },
            Self::Rgb { r, g, b } => format!("#{r:02X}{g:02X}{b:02X}"),
            Self::Flags(f) => format!("{f:#x}"),
        }
    }
}

pub fn numeric_bounds(path: &FieldPath) -> Option<(f64, f64)> {
    let path = path.as_str();
    if matches!(path, "attributes.ca" | "attributes.pa" | "attributes.rca") {
        Some((1.0, 200.0))
    } else if path == "reputation" {
        Some((1.0, 10_000.0))
    } else if path.starts_with("position.")
        || path.starts_with("facilities.")
        || path.starts_with("footedness.")
        || path.starts_with("attributes.")
    {
        Some((1.0, 20.0))
    } else {
        match path {
            "condition.morale" | "condition.fitness" | "condition.sharpness" => Some((1.0, 100.0)),
            "contract.years_remaining" => Some((0.0, 99.0)),
            "age" => Some((14.0, 60.0)),
            "dob.year" => Some((1950.0, 2015.0)),
            "height" => Some((120.0, 230.0)),
            "injury.days_remaining" => Some((0.0, 365.0)),
            "ban.matches_remaining" => Some((0.0, 50.0)),
            "stadium.capacity" => Some((0.0, 250_000.0)),
            _ => None,
        }
    }
}

pub fn attr_20_fields(entity: &Entity, include_positions: bool) -> Vec<(FieldPath, FieldValue)> {
    entity
        .fields
        .iter()
        .filter(|(path, _)| {
            let path = path.as_str();
            let attribute = path.starts_with("attributes.");
            let position_or_foot = include_positions
                && (path.starts_with("position.") || path.starts_with("footedness."));
            (attribute || position_or_foot)
                && numeric_bounds(&FieldPath::from(path)) == Some((1.0, 20.0))
        })
        .map(|(path, value)| (path.clone(), value.clone()))
        .collect()
}

pub fn field_catalog(kind: EntityKind) -> Vec<FieldMetadata> {
    let mut fields = Vec::new();
    let mut add = |path: &str, category: &str, min: Option<f64>, max: Option<f64>, unit: Option<&str>| {
        fields.push(FieldMetadata {
            path: FieldPath::from(path),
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
            for path in [
                "attributes.coaching",
                "attributes.defending_coaching",
                "attributes.fitness_coaching",
                "attributes.goalkeeping_coaching",
                "attributes.possession_coaching",
                "attributes.technical_coaching",
                "attributes.tactical",
                "attributes.set_pieces_coaching",
                "attributes.working_with_youngsters",
                "attributes.determination",
                "attributes.man_management",
                "attributes.motivating",
                "attributes.discipline",
                "attributes.judging_ability",
                "attributes.judging_potential",
                "attributes.judging_staff",
                "attributes.tactical_knowledge",
                "attributes.data_analysis",
                "attributes.negotiating",
                "attributes.physiotherapy",
                "attributes.sports_science",
                "attributes.adaptability",
                "attributes.hidden.ambition",
                "attributes.hidden.loyalty",
                "attributes.hidden.pressure",
                "attributes.hidden.professionalism",
                "attributes.hidden.sportsmanship",
                "attributes.hidden.temperament",
                "attributes.hidden.controversy",
                "attributes.mental",
                "attributes.scouting",
                "attributes.attacking_coaching",
            ] {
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
            Ok(Self::from(value))
        }

    }
}

/// Calculates synced `attributes.ca` and `attributes.pa` updates whenever 1-20 `attributes.*`
/// fields are edited (or when `ca` is raised above `pa`).
pub fn recompute_ca_pa(
    entity: &Entity,
    updated: &std::collections::BTreeMap<FieldPath, FieldValue>,
) -> Vec<(FieldPath, FieldValue)> {
    if !matches!(entity.kind, EntityKind::Player | EntityKind::Staff) {
        return Vec::new();
    }
    let ca_path = FieldPath::from("attributes.ca");
    let pa_path = FieldPath::from("attributes.pa");

    let touched_attr_20 = updated.keys().any(|p| {
        p.0.starts_with("attributes.")
            && !matches!(p.as_str(), "attributes.ca" | "attributes.pa" | "attributes.rca")
            && numeric_bounds(p) == Some((1.0, 20.0))
    });
    let explicit_ca = updated.contains_key(&ca_path);
    let explicit_pa = updated.contains_key(&pa_path);

    let mut out = Vec::new();
    let get_merged = |path: &FieldPath| -> Option<f64> {
        updated
            .get(path)
            .or_else(|| entity.fields.get(path))
            .and_then(FieldValue::as_f64)
    };

    let current_ca_val = entity.fields.get(&ca_path);
    let current_pa_val = entity.fields.get(&pa_path);
    let mut target_ca = get_merged(&ca_path);

    if touched_attr_20 && !explicit_ca && current_ca_val.is_some() {
        let is_gk = entity.kind == EntityKind::Player
            && get_merged(&FieldPath::from("position.goalkeeper")).unwrap_or(0.0) >= 15.0;
        let mut sum = 0.0;
        let mut count = 0usize;
        for (path, orig_val) in &entity.fields {
            if !path.0.starts_with("attributes.") {
                continue;
            }
            if matches!(path.as_str(), "attributes.ca" | "attributes.pa" | "attributes.rca") {
                continue;
            }
            if numeric_bounds(path) != Some((1.0, 20.0)) {
                continue;
            }
            if entity.kind == EntityKind::Player {
                if path.0.starts_with("attributes.hidden.") {
                    continue;
                }
                if is_gk && path.0.starts_with("attributes.technical.") {
                    continue;
                }
                if !is_gk && path.0.starts_with("attributes.goalkeeping.") {
                    continue;
                }
            }
            let v = updated.get(path).unwrap_or(orig_val).as_f64();
            if let Some(num) = v {
                sum += num;
                count += 1;
            }
        }
        if count > 0 {
            let avg = sum / count as f64;
            // Calibrated to Football Manager's actual CA attribute-cost curve so the game engine
            // never nerfs edited attributes back down (all-15s ≈ 190 CA, all-12s ≈ 125 CA, all-10s ≈ 90 CA).
            let est_ca = if avg <= 10.0 {
                (avg * 9.0).round()
            } else if avg <= 14.0 {
                (90.0 + (avg - 10.0) * 18.75).round()
            } else {
                (165.0 + (avg - 14.0) * 23.0).round()
            }
            .clamp(1.0, 200.0);
            target_ca = Some(est_ca);
            if let Some(old_ca) = current_ca_val {
                if let Some(new_ca) = old_ca.with_numeric(est_ca) {
                    if &new_ca != old_ca {
                        out.push((ca_path.clone(), new_ca));
                    }
                }
            }
            let rca_path = FieldPath::from("attributes.rca");
            if let Some(old_rca) = entity.fields.get(&rca_path) {
                if let Some(new_rca) = old_rca.with_numeric(est_ca) {
                    if &new_rca != old_rca {
                        out.push((rca_path, new_rca));
                    }
                }
            }
        }
    }

    if !explicit_pa {
        if let (Some(ca), Some(old_pa)) = (target_ca, current_pa_val) {
            let cur_pa = old_pa.as_f64().unwrap_or(0.0);
            if ca > cur_pa {
                if let Some(new_pa) = old_pa.with_numeric(ca.clamp(1.0, 200.0)) {
                    if &new_pa != old_pa {
                        out.push((pa_path, new_pa));
                    }
                }
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn player_catalog_covers_fourteen_positions_and_attribute_ranges() {
        let catalog = field_catalog(EntityKind::Player);
        assert_eq!(catalog.iter().filter(|field| field.category == "Positions").count(), 14);
        assert_eq!(numeric_bounds(&FieldPath::from("attributes.pa")), Some((1.0, 200.0)));
        assert!(catalog.iter().any(|field| field.path.0 == "attributes.pa" && field.max == Some(200.0)));
        assert_eq!(numeric_bounds(&FieldPath::from("attributes.technical.finishing")), Some((1.0, 20.0)));
    }

    #[test]
    fn attribute_20_helper_filters_by_bounds_and_handles_sparse_entities() {
        let entity = Entity {
            id: super::super::EntityId(1),
            kind: EntityKind::Player,
            name: "Sparse".into(),
            fields: BTreeMap::from([
                (FieldPath::from("attributes.technical.finishing"), FieldValue::U8(12)),
                (FieldPath::from("attributes.hidden.professionalism"), FieldValue::I16(15)),
                (FieldPath::from("attributes.ca"), FieldValue::U8(100)),
                (FieldPath::from("attributes.pa"), FieldValue::U8(180)),
                (FieldPath::from("age"), FieldValue::U8(20)),
                (FieldPath::from("reputation"), FieldValue::I32(5000)),
                (FieldPath::from("contract.wage"), FieldValue::I64(100_000)),
                (FieldPath::from("condition.morale"), FieldValue::U8(20)),
                (FieldPath::from("position.striker"), FieldValue::U8(18)),
                (FieldPath::from("footedness.left"), FieldValue::U8(17)),
            ]),
        };

        let attributes = attr_20_fields(&entity, false);
        assert_eq!(attributes.len(), 2);
        assert!(attributes.iter().any(|(path, _)| path.0 == "attributes.technical.finishing"));
        assert!(attributes.iter().any(|(path, _)| path.0 == "attributes.hidden.professionalism"));
        assert_eq!(attr_20_fields(&entity, true).len(), 4);
    }

    #[test]
    fn recompute_ca_pa_scales_from_outfield_attributes_and_bumps_pa() {
        let entity = Entity {
            id: super::super::EntityId(2),
            kind: EntityKind::Player,
            name: "Star".into(),
            fields: BTreeMap::from([
                (FieldPath::from("attributes.ca"), FieldValue::U8(120)),
                (FieldPath::from("attributes.pa"), FieldValue::U8(150)),
                (FieldPath::from("attributes.technical.finishing"), FieldValue::U8(12)),
                (FieldPath::from("attributes.mental.composure"), FieldValue::U8(12)),
                (FieldPath::from("attributes.physical.pace"), FieldValue::U8(12)),
                (FieldPath::from("attributes.goalkeeping.reflexes"), FieldValue::U8(1)),
                (FieldPath::from("position.goalkeeper"), FieldValue::U8(1)),
            ]),
        };
        let updates = BTreeMap::from([
            (FieldPath::from("attributes.technical.finishing"), FieldValue::U8(20)),
            (FieldPath::from("attributes.mental.composure"), FieldValue::U8(20)),
            (FieldPath::from("attributes.physical.pace"), FieldValue::U8(20)),
        ]);
        let synced = recompute_ca_pa(&entity, &updates);
        assert!(synced.contains(&(FieldPath::from("attributes.ca"), FieldValue::U8(200))));
        assert!(synced.contains(&(FieldPath::from("attributes.pa"), FieldValue::U8(200))));
    }
}
