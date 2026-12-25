//! Built-in League → Club classifier for fast `League -> Club -> Player` browsing.
//!
//! Note: FM26's native competition-table pointer on clubs is not yet mapped in open-source
//! schemas, so top-5 European leagues (plus Demo clubs) are classified here using exact/folded
//! club names, and every remaining live club is kept accessible under `"Other Clubs"`.

use crate::{
    model::{Entity, EntityId, FieldValue},
    search::fold_ascii,
};
use std::collections::{BTreeMap, HashMap, HashSet};

pub const KNOWN_LEAGUES: &[&str] = &[
    "La Liga",
    "Premier League",
    "Bundesliga",
    "Serie A",
    "Ligue 1",
    "Other Clubs",
];

const LA_LIGA: &[&str] = &[
    "barcelona", "real madrid", "atletico", "sevilla", "athletic club", "athletic bilbao",
    "real sociedad", "villarreal", "real betis", "valencia", "girona", "osasuna",
    "celta", "mallorca", "getafe", "rayo vallecano", "alaves", "las palmas",
    "leganes", "espanyol", "valladolid", "almeria", "granada", "cadiz",
    "demo club 01", "demo club 02", "demo club 03",
];

const PREMIER_LEAGUE: &[&str] = &[
    "arsenal", "aston villa", "bournemouth", "brentford", "brighton", "chelsea",
    "crystal palace", "everton", "fulham", "ipswich", "leicester", "liverpool",
    "manchester city", "manchester united", "man city", "man utd", "newcastle",
    "nottingham forest", "southampton", "tottenham", "west ham", "wolverhampton", "wolves",
    "demo club 04", "demo club 05", "demo club 06",
];

const BUNDESLIGA: &[&str] = &[
    "bayern munchen", "bayern munich", "borussia dortmund", "rb leipzig", "bayer leverkusen",
    "eintracht frankfurt", "stuttgart", "freiburg", "wolfsburg", "monchengladbach",
    "werder bremen", "hoffenheim", "mainz", "augsburg", "union berlin", "bochum",
    "st. pauli", "heidenheim", "holstein kiel",
    "demo club 07", "demo club 08", "demo club 09",
];

const SERIE_A: &[&str] = &[
    "internazionale", "inter milan", "ac milan", "milan", "juventus", "napoli",
    "as roma", "roma", "lazio", "atalanta", "fiorentina", "bologna", "torino",
    "udinese", "genoa", "monza", "cagliari", "hellas verona", "verona", "lecce",
    "empoli", "parma", "como", "venezia",
    "demo club 10", "demo club 11", "demo club 12",
];

const LIGUE_1: &[&str] = &[
    "paris saint-germain", "psg", "monaco", "marseille", "lyon", "lyonnais",
    "lille", "nice", "lens", "rennes", "reims", "strasbourg", "toulouse",
    "montpellier", "nantes", "brest", "auxerre", "angers", "saint-etienne", "le havre",
];

fn matches_any(folded: &str, patterns: &[&str]) -> bool {
    patterns.iter().any(|p| folded == *p || folded.starts_with(p) || (p.len() >= 6 && folded.contains(p)))
}

/// Returns `false` for reserve, youth, B/C/II, women's, and feeder teams so league dropdowns
/// stay focused on real first-division senior clubs.
pub fn is_first_division_club(club_name: &str) -> bool {
    let folded = fold_ascii(club_name.trim());
    if folded.is_empty() {
        return false;
    }
    const EXCLUDED_TOKENS: &[&str] = &[
        " ii", " iii", " b", " c", " u17", " u18", " u19", " u20", " u21", " u23",
        "atletic", "castilla", "fabril", "mestalla", "juvenil", "reserves", "reserve",
        "women", "femenino", "feminin", "frauen", "femminile", "academy", "youth",
        "promesas", "deportivo b", "sanse", "mirandes b", "vetusta",
    ];
    for tok in EXCLUDED_TOKENS {
        if folded.ends_with(tok) || folded.contains(&format!("{tok} ")) {
            return false;
        }
    }
    true
}

pub fn classify_club_league(club_name: &str) -> &'static str {
    let folded = fold_ascii(club_name.trim());
    if folded.is_empty() || !is_first_division_club(club_name) {
        return "Other Clubs";
    }
    if folded == "barcelona" || folded == "real madrid" || folded == "atletico de madrid" {
        return "La Liga";
    }
    if matches_any(&folded, LA_LIGA) {
        "La Liga"
    } else if matches_any(&folded, PREMIER_LEAGUE) {
        "Premier League"
    } else if matches_any(&folded, BUNDESLIGA) {
        "Bundesliga"
    } else if matches_any(&folded, SERIE_A) {
        "Serie A"
    } else if matches_any(&folded, LIGUE_1) {
        "Ligue 1"
    } else {
        "Other Clubs"
    }
}

/// Core matchday position buckets for balanced per-club league auto-picking.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PositionSlot {
    Gk,
    Cb,
    Fb,   // LB, RB, LWB, RWB
    Dm,   // CDM
    Cm,   // CM
    Cam,  // CAM
    Wing, // LW, RW, LM, RM
    St,   // ST
}

/// Priority order for round 1 (always starts with GK, then balanced spine + flanks).
pub const ALL_SLOT_PRIORITY: &[PositionSlot] = &[
    PositionSlot::Gk,
    PositionSlot::Cb,
    PositionSlot::Cm,
    PositionSlot::St,
    PositionSlot::Fb,
    PositionSlot::Cam,
    PositionSlot::Wing,
    PositionSlot::Dm,
];

/// Priority order for rounds 2+ — excludes GK so at most 1 GK is ever picked per club.
pub const OUTFIELD_PRIORITY: &[PositionSlot] = &[
    PositionSlot::Cb,
    PositionSlot::Cm,
    PositionSlot::St,
    PositionSlot::Fb,
    PositionSlot::Cam,
    PositionSlot::Wing,
    PositionSlot::Dm,
];

/// Standard top-flight club counts so broad name classifiers never pull in lower-division teams.
pub fn league_first_division_cap(league: &str) -> Option<usize> {
    match league {
        "La Liga" | "Premier League" | "Serie A" => Some(20),
        "Bundesliga" | "Ligue 1" => Some(18),
        _ => None,
    }
}

/// Returns the player's highest-rated matchday `PositionSlot`, if any position rating is > 0.
pub fn player_best_slot(player: &Entity) -> Option<PositionSlot> {
    const MAP: &[(&str, PositionSlot)] = &[
        ("position.goalkeeper", PositionSlot::Gk),
        ("position.centre_back", PositionSlot::Cb),
        ("position.left_back", PositionSlot::Fb),
        ("position.right_back", PositionSlot::Fb),
        ("position.wing_back_left", PositionSlot::Fb),
        ("position.wing_back_right", PositionSlot::Fb),
        ("position.defensive_midfield", PositionSlot::Dm),
        ("position.central_midfield", PositionSlot::Cm),
        ("position.left_midfield", PositionSlot::Wing),
        ("position.right_midfield", PositionSlot::Wing),
        ("position.attacking_midfield_centre", PositionSlot::Cam),
        ("position.attacking_midfield_left", PositionSlot::Wing),
        ("position.attacking_midfield_right", PositionSlot::Wing),
        ("position.striker", PositionSlot::St),
    ];
    let mut best: Option<(PositionSlot, f64)> = None;
    for &(field, slot) in MAP {
        let Some(score) = player.field(field).and_then(FieldValue::as_f64) else {
            continue;
        };
        if score <= 0.0 {
            continue;
        }
        if best.map_or(true, |(_, b)| score > b) {
            best = Some((slot, score));
        }
    }
    best.map(|(slot, _)| slot)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LeagueAutoPickResult {
    pub league: String,
    pub clubs_matched: usize,
    pub per_club: usize,
    pub short_clubs: usize,
    pub selected_ids: Vec<EntityId>,
}

/// Picks up to `per_club` position-balanced players from every first-division club in `league`.
/// Hard invariant: **at most 1 GK per club**, even when `per_club` exceeds the 8 position slots
/// or a club lacks outfield players in some slot.
/// When `max_ca` is `Some(cap)`, club popularity is still ranked on the full squad, while only
/// players with `CA <= cap` are eligible to be drafted.
pub fn pick_balanced_players_for_league(
    players: &[Entity],
    league: &str,
    per_club: usize,
    cap_top_division: bool,
    max_ca: Option<u8>,
) -> LeagueAutoPickResult {
    if per_club == 0 {
        return LeagueAutoPickResult {
            league: league.to_owned(),
            clubs_matched: 0,
            per_club,
            short_clubs: 0,
            selected_ids: Vec::new(),
        };
    }

    // Group player indices by club_name for matching first-division clubs.
    let mut by_club: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, player) in players.iter().enumerate() {
        let Some(FieldValue::String(cname)) = player.field("club_name") else {
            continue;
        };
        if cname.trim().is_empty() || !is_first_division_club(cname) {
            continue;
        }
        if classify_club_league(cname) != league {
            continue;
        }
        by_club.entry(cname.clone()).or_default().push(idx);
    }

    let player_ca = |idx: usize| -> f64 {
        players[idx].field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0)
    };
    let player_pa = |idx: usize| -> f64 {
        players[idx].field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0)
    };

    // Rank clubs by popularity (top-5 squad CA sum) descending, tie-break by club name.
    let mut ranked_clubs: Vec<(String, f64, Vec<usize>)> = by_club
        .into_iter()
        .map(|(club, mut indices)| {
            indices.sort_by(|&a, &b| {
                player_ca(b)
                    .total_cmp(&player_ca(a))
                    .then_with(|| player_pa(b).total_cmp(&player_pa(a)))
                    .then_with(|| players[a].id.0.cmp(&players[b].id.0))
            });
            let top5_ca: f64 = indices.iter().take(5).map(|&i| player_ca(i)).sum();
            (club, top5_ca, indices)
        })
        .collect();

    ranked_clubs.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    if cap_top_division {
        if let Some(cap) = league_first_division_cap(league) {
            ranked_clubs.truncate(cap);
        }
    }

    let mut selected_ids = Vec::with_capacity(ranked_clubs.len() * per_club);
    let mut short_clubs = 0usize;

    for (_club, _score, indices) in &ranked_clubs {
        let eligible: Vec<usize> = match max_ca {
            Some(cap) => indices
                .iter()
                .copied()
                .filter(|&idx| player_ca(idx) <= f64::from(cap))
                .collect(),
            None => indices.clone(),
        };
        let mut buckets: HashMap<PositionSlot, Vec<usize>> = HashMap::new();
        let mut slot_by_idx: HashMap<usize, Option<PositionSlot>> = HashMap::with_capacity(eligible.len());
        for &idx in &eligible {
            let slot = player_best_slot(&players[idx]);
            slot_by_idx.insert(idx, slot);
            if let Some(s) = slot {
                buckets.entry(s).or_default().push(idx);
            }
        }

        let mut picked: Vec<usize> = Vec::with_capacity(per_club);
        let mut used: HashSet<usize> = HashSet::with_capacity(per_club);
        let mut cursor: HashMap<PositionSlot, usize> = HashMap::new();

        let take_from_slot = |slot: PositionSlot,
                              buckets: &HashMap<PositionSlot, Vec<usize>>,
                              cursor: &mut HashMap<PositionSlot, usize>,
                              used: &mut HashSet<usize>|
         -> Option<usize> {
            let list = buckets.get(&slot)?;
            let pos = cursor.entry(slot).or_insert(0);
            while *pos < list.len() {
                let candidate = list[*pos];
                *pos += 1;
                if used.insert(candidate) {
                    return Some(candidate);
                }
            }
            None
        };

        // Round 1: pick 1 from each slot in ALL_SLOT_PRIORITY (guarantees at most 1 GK).
        for &slot in ALL_SLOT_PRIORITY {
            if picked.len() >= per_club {
                break;
            }
            if let Some(idx) = take_from_slot(slot, &buckets, &mut cursor, &mut used) {
                picked.push(idx);
            }
        }

        // Rounds 2+: cycle OUTFIELD_PRIORITY only (never a 2nd GK).
        while picked.len() < per_club {
            let mut progressed = false;
            for &slot in OUTFIELD_PRIORITY {
                if picked.len() >= per_club {
                    break;
                }
                if let Some(idx) = take_from_slot(slot, &buckets, &mut cursor, &mut used) {
                    picked.push(idx);
                    progressed = true;
                }
            }
            if !progressed {
                break;
            }
        }

        // Fallback: fill remaining picks with highest-CA unselected outfield players (never 2nd GK).
        if picked.len() < per_club {
            for &idx in &eligible {
                if picked.len() >= per_club {
                    break;
                }
                if slot_by_idx.get(&idx).copied().flatten() == Some(PositionSlot::Gk) {
                    continue;
                }
                if used.insert(idx) {
                    picked.push(idx);
                }
            }
        }

        if picked.len() < per_club {
            short_clubs += 1;
        }
        for idx in picked {
            selected_ids.push(players[idx].id);
        }
    }

    LeagueAutoPickResult {
        league: league.to_owned(),
        clubs_matched: ranked_clubs.len(),
        per_club,
        short_clubs,
        selected_ids,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EntityKind, FieldPath};

    fn make_player(id: u32, club: &str, ca: u8, pa: u8, pos_field: Option<&str>) -> Entity {
        let mut fields = BTreeMap::new();
        fields.insert(FieldPath::from("club_name"), FieldValue::String(club.into()));
        fields.insert(FieldPath::from("attributes.ca"), FieldValue::U8(ca));
        fields.insert(FieldPath::from("attributes.pa"), FieldValue::U8(pa));
        if let Some(pos) = pos_field {
            fields.insert(FieldPath::from(pos), FieldValue::U8(20));
        }
        Entity {
            id: EntityId(id),
            kind: EntityKind::Player,
            name: format!("Player {id}"),
            fields,
        }
    }

    fn count_gks(players: &[Entity], ids: &[EntityId]) -> usize {
        ids.iter()
            .filter(|id| {
                players
                    .iter()
                    .find(|p| &p.id == *id)
                    .and_then(player_best_slot)
                    == Some(PositionSlot::Gk)
            })
            .count()
    }

    #[test]
    fn auto_pick_eight_covers_every_match_position_with_one_gk() {
        let roster = vec![
            make_player(1, "Barcelona", 180, 185, Some("position.goalkeeper")),
            make_player(2, "Barcelona", 175, 180, Some("position.goalkeeper")),
            make_player(3, "Barcelona", 185, 190, Some("position.centre_back")),
            make_player(4, "Barcelona", 182, 188, Some("position.right_back")),
            make_player(5, "Barcelona", 179, 184, Some("position.defensive_midfield")),
            make_player(6, "Barcelona", 188, 195, Some("position.central_midfield")),
            make_player(7, "Barcelona", 184, 192, Some("position.attacking_midfield_centre")),
            make_player(8, "Barcelona", 190, 198, Some("position.attacking_midfield_right")),
            make_player(9, "Barcelona", 187, 190, Some("position.striker")),
        ];
        let res = pick_balanced_players_for_league(&roster, "La Liga", 8, true, None);
        assert_eq!(res.clubs_matched, 1);
        assert_eq!(res.selected_ids.len(), 8);
        assert_eq!(count_gks(&roster, &res.selected_ids), 1);
        assert!(res.selected_ids.contains(&EntityId(1)));
        assert!(!res.selected_ids.contains(&EntityId(2)));
    }

    #[test]
    fn auto_pick_five_picks_balanced_positions_and_one_gk() {
        let roster = vec![
            make_player(1, "Barcelona", 180, 185, Some("position.goalkeeper")),
            make_player(2, "Barcelona", 179, 184, Some("position.goalkeeper")),
            make_player(3, "Barcelona", 185, 190, Some("position.centre_back")),
            make_player(4, "Barcelona", 182, 188, Some("position.left_back")),
            make_player(5, "Barcelona", 188, 195, Some("position.central_midfield")),
            make_player(6, "Barcelona", 190, 198, Some("position.striker")),
            make_player(7, "Barcelona", 187, 192, Some("position.attacking_midfield_left")),
        ];
        let res = pick_balanced_players_for_league(&roster, "La Liga", 5, true, None);
        assert_eq!(res.selected_ids.len(), 5);
        assert_eq!(count_gks(&roster, &res.selected_ids), 1);
        for expected in [1, 3, 4, 5, 6] {
            assert!(res.selected_ids.contains(&EntityId(expected)));
        }
    }

    #[test]
    fn auto_pick_over_eight_never_adds_second_gk() {
        let mut roster = vec![
            make_player(1, "Real Madrid", 190, 190, Some("position.goalkeeper")),
            make_player(2, "Real Madrid", 185, 185, Some("position.goalkeeper")),
            make_player(3, "Real Madrid", 175, 175, Some("position.goalkeeper")),
        ];
        let outfield = [
            "position.centre_back", "position.centre_back",
            "position.right_back", "position.left_back",
            "position.defensive_midfield", "position.central_midfield",
            "position.central_midfield", "position.attacking_midfield_centre",
            "position.attacking_midfield_left", "position.attacking_midfield_right",
            "position.striker", "position.striker",
        ];
        for (i, pos) in outfield.iter().enumerate() {
            roster.push(make_player(10 + i as u32, "Real Madrid", 180 - i as u8, 185, Some(pos)));
        }
        let res = pick_balanced_players_for_league(&roster, "La Liga", 12, true, None);
        assert_eq!(res.selected_ids.len(), 12);
        assert_eq!(count_gks(&roster, &res.selected_ids), 1);
        assert!(res.selected_ids.contains(&EntityId(1)));
        assert!(!res.selected_ids.contains(&EntityId(2)));
        assert!(!res.selected_ids.contains(&EntityId(3)));
    }

    #[test]
    fn auto_pick_fallback_fills_missing_slots_with_outfield_only() {
        let roster = vec![
            make_player(1, "Sevilla", 170, 175, Some("position.goalkeeper")),
            make_player(2, "Sevilla", 168, 172, Some("position.goalkeeper")),
            make_player(3, "Sevilla", 165, 170, Some("position.centre_back")),
            make_player(4, "Sevilla", 160, 165, Some("position.centre_back")),
            make_player(5, "Sevilla", 155, 160, Some("position.centre_back")),
        ];
        let res = pick_balanced_players_for_league(&roster, "La Liga", 5, true, None);
        assert_eq!(res.selected_ids.len(), 4); // 1 GK + 3 CB (2nd GK excluded!)
        assert_eq!(res.short_clubs, 1);
        assert_eq!(count_gks(&roster, &res.selected_ids), 1);
    }

    #[test]
    fn auto_pick_caps_top_division_clubs_by_popularity() {
        let clubs = [
            "Barcelona", "Real Madrid", "Atlético de Madrid", "Sevilla", "Athletic Club",
            "Real Sociedad", "Villarreal", "Real Betis", "Valencia", "Girona",
            "Osasuna", "Celta", "Mallorca", "Getafe", "Rayo Vallecano",
            "Alaves", "Las Palmas", "Leganes", "Espanyol", "Valladolid",
            "Almeria", "Granada", "Cadiz",
        ];
        let mut roster = Vec::new();
        for (ci, club) in clubs.iter().enumerate() {
            roster.push(make_player(
                (ci * 10 + 1) as u32,
                club,
                190 - ci as u8,
                195 - ci as u8,
                Some("position.striker"),
            ));
        }
        let res = pick_balanced_players_for_league(&roster, "La Liga", 1, true, None);
        assert_eq!(res.clubs_matched, 20);
        assert_eq!(res.selected_ids.len(), 20);
    }

    #[test]
    fn auto_pick_max_ca_excludes_players_at_or_above_cap() {
        let roster = vec![
            make_player(1, "Barcelona", 185, 190, Some("position.goalkeeper")),
            make_player(2, "Barcelona", 145, 160, Some("position.goalkeeper")),
            make_player(3, "Barcelona", 150, 175, Some("position.striker")),
            make_player(4, "Barcelona", 149, 170, Some("position.striker")),
            make_player(5, "Barcelona", 140, 165, Some("position.centre_back")),
        ];
        let res = pick_balanced_players_for_league(&roster, "La Liga", 3, true, Some(149));
        assert_eq!(res.selected_ids.len(), 3);
        assert!(res.selected_ids.contains(&EntityId(2)));
        assert!(res.selected_ids.contains(&EntityId(4)));
        assert!(res.selected_ids.contains(&EntityId(5)));
        assert!(!res.selected_ids.contains(&EntityId(1)));
        assert!(!res.selected_ids.contains(&EntityId(3)));
    }

    #[test]
    fn classifies_major_clubs_across_top_leagues() {
        assert_eq!(classify_club_league("Barcelona"), "La Liga");
        assert_eq!(classify_club_league("Atlético de Madrid"), "La Liga");
        assert_eq!(classify_club_league("FC Bayern München"), "Bundesliga");
        assert_eq!(classify_club_league("Arsenal"), "Premier League");
        assert_eq!(classify_club_league("Juventus"), "Serie A");
        assert_eq!(classify_club_league("Paris Saint-Germain"), "Ligue 1");
        assert_eq!(classify_club_league("Demo Club 01"), "La Liga");
        assert_eq!(classify_club_league("Random FC"), "Other Clubs");
        assert!(!is_first_division_club("Barcelona Atlètic"));
        assert!(!is_first_division_club("FC Bayern München II"));
        assert!(!is_first_division_club("Real Madrid Castilla"));
        assert!(!is_first_division_club("Barcelona Women"));
        assert_eq!(classify_club_league("Barcelona U19"), "Other Clubs");
    }
}
