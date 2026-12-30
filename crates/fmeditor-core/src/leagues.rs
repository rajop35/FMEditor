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

/// **EXACT** normalized 2025–26 La Liga first-division clubs (20 teams) + official/short/FM26 aliases.
/// NO substring matching is ever used, so lower-division namesakes like "Atlético Astorga" or
/// "Barcelona SC" can NEVER leak into La Liga.
const LA_LIGA: &[&str] = &[
    // 1. Alavés
    "alaves", "deportivo alaves", "d. alaves",
    // 2. Athletic Club
    "athletic club", "athletic bilbao", "athletic", "a. bilbao", "a. club",
    // 3. Atlético Madrid
    "atletico madrid", "atletico de madrid", "club atletico de madrid", "a. madrid", "atl. madrid",
    // 4. Barcelona
    "barcelona", "fc barcelona", "f.c. barcelona",
    // 5. Celta Vigo
    "celta", "celta vigo", "celta de vigo", "rc celta", "rc celta de vigo",
    // 6. Elche
    "elche", "elche cf",
    // 7. Espanyol
    "espanyol", "rcd espanyol", "rcd espanyol de barcelona", "espanyol barcelona",
    // 8. Getafe
    "getafe", "getafe cf",
    // 9. Girona
    "girona", "girona fc",
    // 10. Levante
    "levante", "levante ud",
    // 11. Mallorca
    "mallorca", "rcd mallorca",
    // 12. Osasuna (FM26 unlicensed default: Atlético Pamplona)
    "osasuna", "ca osasuna", "atletico pamplona",
    // 13. Rayo Vallecano
    "rayo vallecano", "rayo",
    // 14. Real Betis (FM26 unlicensed default: Real Hispalis)
    "real betis", "real betis balompie", "betis", "r. betis", "real hispalis",
    // 15. Real Madrid
    "real madrid", "real madrid cf", "r. madrid",
    // 16. Real Oviedo
    "real oviedo", "oviedo", "r. oviedo",
    // 17. Real Sociedad (FM26 unlicensed default: Real San Sebastián)
    "real sociedad", "r. sociedad", "real san sebastian",
    // 18. Sevilla
    "sevilla", "sevilla fc",
    // 19. Valencia
    "valencia", "valencia cf",
    // 20. Villarreal
    "villarreal", "villarreal cf",
    // Demo mode clubs
    "demo club 01", "demo club 02", "demo club 03",
];

/// **EXACT** normalized 2025–26 Premier League first-division clubs (20 teams).
const PREMIER_LEAGUE: &[&str] = &[
    // 1. Arsenal
    "arsenal", "arsenal fc",
    // 2. Aston Villa
    "aston villa", "aston villa fc",
    // 3. Bournemouth
    "bournemouth", "afc bournemouth",
    // 4. Brentford
    "brentford", "brentford fc",
    // 5. Brighton & Hove Albion
    "brighton", "brighton & hove albion", "brighton and hove albion", "brighton & hove",
    // 6. Burnley
    "burnley", "burnley fc",
    // 7. Chelsea
    "chelsea", "chelsea fc",
    // 8. Crystal Palace
    "crystal palace", "c. palace",
    // 9. Everton
    "everton", "everton fc",
    // 10. Fulham
    "fulham", "fulham fc",
    // 11. Leeds United
    "leeds", "leeds united", "leeds utd",
    // 12. Liverpool
    "liverpool", "liverpool fc",
    // 13. Manchester City
    "man city", "man. city", "manchester city", "m. city",
    // 14. Manchester United
    "man utd", "man. utd", "man united", "man. united", "manchester united", "manchester utd",
    // 15. Newcastle United
    "newcastle", "newcastle united", "newcastle utd",
    // 16. Nottingham Forest
    "nottingham forest", "nottm forest", "nott'm forest", "nottingham",
    // 17. Sunderland
    "sunderland", "sunderland afc",
    // 18. Tottenham Hotspur
    "tottenham", "tottenham hotspur", "spurs",
    // 19. West Ham United
    "west ham", "west ham united", "west ham utd",
    // 20. Wolverhampton Wanderers
    "wolves", "wolverhampton", "wolverhampton wanderers",
    // Demo mode clubs
    "demo club 04", "demo club 05", "demo club 06",
];

/// **EXACT** normalized 2025–26 Serie A first-division clubs (20 teams) + known unlicensed aliases.
const SERIE_A: &[&str] = &[
    // 1. Atalanta
    "atalanta", "atalanta bc", "bergamo calcio",
    // 2. Bologna
    "bologna", "bologna fc", "bologna fc 1909",
    // 3. Cagliari
    "cagliari", "cagliari calcio",
    // 4. Como
    "como", "como 1907",
    // 5. Cremonese
    "cremonese", "us cremonese",
    // 6. Fiorentina
    "fiorentina", "acf fiorentina",
    // 7. Genoa
    "genoa", "genoa cfc",
    // 8. Hellas Verona
    "hellas verona", "verona",
    // 9. Inter
    "inter", "inter milan", "internazionale", "fc internazionale", "fc internazionale milano", "blu-neri",
    // 10. Juventus
    "juventus", "juventus fc", "juve", "zebre", "piemonte calcio",
    // 11. Lazio
    "lazio", "ss lazio", "latium",
    // 12. Lecce
    "lecce", "us lecce",
    // 13. AC Milan
    "ac milan", "milan", "casciavit", "milan lombardia",
    // 14. Napoli
    "napoli", "ssc napoli", "parthenope",
    // 15. Parma
    "parma", "parma calcio", "parma calcio 1913",
    // 16. Pisa
    "pisa", "pisa sc", "ac pisa", "pisa sporting club",
    // 17. Roma
    "roma", "as roma",
    // 18. Sassuolo
    "sassuolo", "us sassuolo", "us sassuolo calcio",
    // 19. Torino
    "torino", "torino fc",
    // 20. Udinese
    "udinese", "udinese calcio",
    // Demo mode clubs
    "demo club 07", "demo club 08", "demo club 09",
];

/// **EXACT** normalized 2025–26 Bundesliga first-division clubs (18 teams).
const BUNDESLIGA: &[&str] = &[
    // 1. FC Augsburg
    "augsburg", "fc augsburg",
    // 2. FC Bayern München
    "bayern", "bayern munich", "bayern munchen", "fc bayern", "fc bayern munich", "fc bayern munchen",
    // 3. Borussia Dortmund
    "dortmund", "b. dortmund", "borussia dortmund", "bvb",
    // 4. Eintracht Frankfurt
    "frankfurt", "eintracht frankfurt", "e. frankfurt", "sge",
    // 5. SC Freiburg
    "freiburg", "sc freiburg",
    // 6. Hamburger SV
    "hamburger sv", "hsv", "hamburg",
    // 7. 1. FC Heidenheim
    "heidenheim", "fc heidenheim", "1. fc heidenheim", "1. fc heidenheim 1846",
    // 8. TSG Hoffenheim
    "hoffenheim", "tsg hoffenheim", "tsg 1899 hoffenheim",
    // 9. 1. FC Köln
    "koln", "fc koln", "1. fc koln", "cologne", "1. fc cologne",
    // 10. RB Leipzig
    "rb leipzig", "leipzig",
    // 11. Bayer Leverkusen
    "leverkusen", "bayer leverkusen", "bayer 04 leverkusen", "b. leverkusen",
    // 12. 1. FSV Mainz 05
    "mainz", "mainz 05", "fsv mainz 05", "1. fsv mainz 05",
    // 13. Borussia Mönchengladbach
    "monchengladbach", "gladbach", "borussia monchengladbach", "b. monchengladbach", "borussia m'gladbach",
    // 14. FC St. Pauli
    "st. pauli", "fc st. pauli", "st pauli", "fc st pauli",
    // 15. VfB Stuttgart
    "stuttgart", "vfb stuttgart",
    // 16. 1. FC Union Berlin
    "union berlin", "fc union berlin", "1. fc union berlin",
    // 17. SV Werder Bremen
    "werder bremen", "sv werder bremen", "werder", "bremen",
    // 18. VfL Wolfsburg
    "wolfsburg", "vfl wolfsburg",
];

/// **EXACT** normalized 2025–26 Ligue 1 first-division clubs (18 teams).
const LIGUE_1: &[&str] = &[
    // 1. Angers
    "angers", "angers sco",
    // 2. Auxerre
    "auxerre", "aj auxerre",
    // 3. Brest
    "brest", "stade brestois", "stade brestois 29",
    // 4. Le Havre
    "le havre", "le havre ac",
    // 5. Lens
    "lens", "rc lens",
    // 6. Lille
    "lille", "losc", "losc lille", "lille osc",
    // 7. Lorient
    "lorient", "fc lorient",
    // 8. Lyon
    "lyon", "olympique lyonnais",
    // 9. Marseille
    "marseille", "olympique de marseille", "olympique marseille",
    // 10. Metz
    "metz", "fc metz",
    // 11. Monaco
    "monaco", "as monaco",
    // 12. Nantes
    "nantes", "fc nantes",
    // 13. Nice
    "nice", "ogc nice",
    // 14. Paris FC
    "paris fc",
    // 15. Paris Saint-Germain
    "paris saint-germain", "paris st-germain", "paris sg", "psg",
    // 16. Rennes
    "rennes", "stade rennais", "stade rennais fc",
    // 17. Strasbourg
    "strasbourg", "rc strasbourg", "rc strasbourg alsace",
    // 18. Toulouse
    "toulouse", "toulouse fc",
    // Demo mode clubs
    "demo club 10", "demo club 11", "demo club 12",
];

fn matches_exact(folded: &str, exact_names: &[&str]) -> bool {
    exact_names.iter().any(|p| folded == *p)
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
    if matches_exact(&folded, LA_LIGA) {
        "La Liga"
    } else if matches_exact(&folded, PREMIER_LEAGUE) {
        "Premier League"
    } else if matches_exact(&folded, BUNDESLIGA) {
        "Bundesliga"
    } else if matches_exact(&folded, SERIE_A) {
        "Serie A"
    } else if matches_exact(&folded, LIGUE_1) {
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

/// Returns the entity's **live** competition/league straight from FM26 save memory when available
/// (automatically tracking promotions & relegations in every future season).
/// Falls back to `classify_club_league(club_name)` only in Demo mode (where `league` is absent).
pub fn entity_league(entity: &Entity) -> &str {
    if let Some(FieldValue::String(live)) = entity.field("league") {
        let trimmed = live.trim();
        if !trimmed.is_empty() {
            return trimmed;
        }
    }
    let cname = match entity.field("club_name") {
        Some(FieldValue::String(s)) => s.as_str(),
        _ => {
            if entity.kind == crate::model::EntityKind::Club {
                entity.name.as_str()
            } else {
                ""
            }
        }
    };
    if cname.is_empty() {
        return "Other Clubs";
    }
    classify_club_league(cname)
}

/// Returns `true` when loaded entities carry live `league` names from `game_plugin.dll`.
pub fn has_live_leagues(players: &[Entity]) -> bool {
    players.iter().any(|p| matches!(p.field("league"), Some(FieldValue::String(s)) if !s.trim().is_empty()))
}

/// Builds the league dropdown list dynamically from the active save's live divisions when attached
/// to FM26 (pinning major top-flight leagues first), or returns `KNOWN_LEAGUES` in Demo mode.
pub fn available_leagues(players: &[Entity]) -> Vec<String> {
    if !has_live_leagues(players) {
        return KNOWN_LEAGUES.iter().map(|s| (*s).to_owned()).collect();
    }
    let mut set: std::collections::BTreeSet<String> = std::collections::BTreeSet::new();
    for p in players {
        if let Some(FieldValue::String(l)) = p.field("league") {
            let trimmed = l.trim();
            if !trimmed.is_empty() {
                set.insert(trimmed.to_owned());
            }
        }
    }
    const PINNED: &[&str] = &[
        "Spanish First Division",
        "Premier League",
        "Italian Serie A",
        "Bundesliga",
        "Ligue 1 McDonald's",
        "La Liga",
        "Serie A",
        "Ligue 1",
    ];
    let mut out = Vec::with_capacity(set.len());
    for pin in PINNED {
        if set.remove(*pin) {
            out.push((*pin).to_owned());
        }
    }
    out.extend(set);
    out
}

/// Zero-copy fast path of `pick_balanced_players_for_league` operating on an already-filtered slice of player references.
pub fn pick_balanced_from_refs(
    players: &[&Entity],
    league: &str,
    per_club: usize,
    cap_top_division: bool,
    max_ca: Option<u8>,
    live_mode: bool,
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

    // Group player indices by club_name for matching clubs.
    let mut by_club: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for (idx, player) in players.iter().enumerate() {
        let Some(FieldValue::String(cname)) = player.field("club_name") else {
            continue;
        };
        if cname.trim().is_empty() {
            continue;
        }
        if !live_mode && !is_first_division_club(cname) {
            continue;
        }
        if entity_league(player) != league {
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

    // Only apply the heuristic cap in Demo mode; in Live FM26 mode the save's division pointer
    // ALREADY contains the exact live club roster (20 / 18 / etc.) for the current season.
    if cap_top_division && !live_mode {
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
            let slot = player_best_slot(players[idx]);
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

/// Picks up to `per_club` position-balanced players from every club currently in `league`.
/// Hard invariant: **at most 1 GK per club**, even when `per_club` exceeds the 8 position slots
/// or a club lacks outfield players in some slot.
/// In Live FM26 mode, membership comes **strictly** from the save's live `league` field
/// (`team+0x50 -> comp+0x40`), so promotions/relegations across seasons are always exact.
pub fn pick_balanced_players_for_league(
    players: &[Entity],
    league: &str,
    per_club: usize,
    cap_top_division: bool,
    max_ca: Option<u8>,
) -> LeagueAutoPickResult {
    let refs: Vec<&Entity> = players.iter().collect();
    let live_mode = has_live_leagues(players);
    pick_balanced_from_refs(&refs, league, per_club, cap_top_division, max_ca, live_mode)
}

/// Picks all clubs belonging to `league` in the active season.
/// In Live FM26 mode, membership comes strictly from the save's live `league` field
/// (`club+0x18 -> senior_team+0x50 -> comp+0x40`), so promoted/relegated clubs update automatically
/// every season without caps. Demo mode uses `classify_club_league` + top-division heuristics.
pub fn pick_clubs_for_league(
    clubs: &[Entity],
    league: &str,
    cap_top_division: bool,
) -> Vec<EntityId> {
    let live_mode = has_live_leagues(clubs);
    let mut matched: Vec<&Entity> = clubs
        .iter()
        .filter(|club| {
            if club.name.trim().is_empty() {
                return false;
            }
            if !live_mode && !is_first_division_club(&club.name) {
                return false;
            }
            entity_league(club) == league
        })
        .collect();

    matched.sort_by(|a, b| {
        let rep_b = b.field("reputation").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let rep_a = a.field("reputation").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let bal_b = b.field("finances.balance").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let bal_a = a.field("finances.balance").and_then(FieldValue::as_f64).unwrap_or(0.0);
        rep_b
            .total_cmp(&rep_a)
            .then_with(|| bal_b.total_cmp(&bal_a))
            .then_with(|| a.name.cmp(&b.name))
    });

    if cap_top_division && !live_mode {
        if let Some(cap) = league_first_division_cap(league) {
            matched.truncate(cap);
        }
    }
    matched.into_iter().map(|c| c.id).collect()
}

/// Picks all staff members employed by `club_name`, optionally filtered by primary role
/// (case-insensitive trimmed equality), sorted by CA descending then PA descending.
pub fn pick_staff_for_club(
    staff: &[Entity],
    club_name: &str,
    role_filter: Option<&str>,
) -> Vec<EntityId> {
    let target_club = club_name.trim();
    if target_club.is_empty() {
        return Vec::new();
    }
    let target_role = role_filter.map(str::trim).filter(|r| !r.is_empty());

    let mut matched: Vec<&Entity> = staff
        .iter()
        .filter(|member| {
            let Some(FieldValue::String(mc)) = member.field("club_name") else {
                return false;
            };
            if !mc.trim().eq_ignore_ascii_case(target_club) {
                return false;
            }
            if let Some(want_role) = target_role {
                let Some(FieldValue::String(role)) = member.field("role") else {
                    return false;
                };
                if !role.trim().eq_ignore_ascii_case(want_role) {
                    return false;
                }
            }
            true
        })
        .collect();

    matched.sort_by(|a, b| {
        let ca_b = b.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let ca_a = a.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let pa_b = b.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let pa_a = a.field("attributes.pa").and_then(FieldValue::as_f64).unwrap_or(0.0);
        ca_b.total_cmp(&ca_a)
            .then_with(|| pa_b.total_cmp(&pa_a))
            .then_with(|| a.name.cmp(&b.name))
    });

    matched.into_iter().map(|s| s.id).collect()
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
            "Alavés", "Elche", "Levante", "Espanyol", "Real Oviedo",
            // Non-La Liga clubs must NOT be included:
            "Atlético Astorga", "Almería", "Granada", "Cádiz", "Valladolid", "Barcelona SC",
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
        assert_eq!(classify_club_league("Atlético Astorga"), "Other Clubs");
        assert_eq!(classify_club_league("Atlético Baleares"), "Other Clubs");
        assert_eq!(classify_club_league("Barcelona SC"), "Other Clubs");
        assert_eq!(classify_club_league("Atlético Pamplona"), "La Liga");
        assert_eq!(classify_club_league("Elche"), "La Liga");
        assert_eq!(classify_club_league("Levante"), "La Liga");
        assert_eq!(classify_club_league("Real Oviedo"), "La Liga");
        assert_eq!(classify_club_league("Almería"), "Other Clubs");
        assert_eq!(classify_club_league("Valladolid"), "Other Clubs");
        assert_eq!(classify_club_league("Burnley"), "Premier League");
        assert_eq!(classify_club_league("Leeds United"), "Premier League");
        assert_eq!(classify_club_league("Sunderland"), "Premier League");
        assert_eq!(classify_club_league("Leicester"), "Other Clubs");
        assert_eq!(classify_club_league("Cremonese"), "Serie A");
        assert_eq!(classify_club_league("Pisa"), "Serie A");
        assert_eq!(classify_club_league("Sassuolo"), "Serie A");
        assert_eq!(classify_club_league("Monza"), "Other Clubs");
        assert_eq!(classify_club_league("Hamburger SV"), "Bundesliga");
        assert_eq!(classify_club_league("1. FC Köln"), "Bundesliga");
        assert_eq!(classify_club_league("Bochum"), "Other Clubs");
        assert_eq!(classify_club_league("Lorient"), "Ligue 1");
        assert_eq!(classify_club_league("Paris FC"), "Ligue 1");
        assert_eq!(classify_club_league("Metz"), "Ligue 1");
        assert_eq!(classify_club_league("Reims"), "Other Clubs");
    }

    #[test]
    fn live_league_field_overrides_static_fallback_for_future_seasons() {
        // Simulates 2026/27: Burnley gets promoted to Premier League, random club promoted too.
        let mut p1 = make_player(1, "Future Promotion FC", 150, 160, Some("position.striker"));
        p1.fields.insert(FieldPath::from("league"), FieldValue::String("Premier League".into()));
        let mut p2 = make_player(2, "Atlético Astorga", 100, 110, Some("position.striker"));
        p2.fields.insert(FieldPath::from("league"), FieldValue::String("Spanish Federation Second Group 1".into()));

        let roster = vec![p1, p2];
        assert!(has_live_leagues(&roster));
        let leagues = available_leagues(&roster);
        assert_eq!(leagues, vec!["Premier League", "Spanish Federation Second Group 1"]);

        let epl = pick_balanced_players_for_league(&roster, "Premier League", 5, true, None);
        assert_eq!(epl.selected_ids, vec![EntityId(1)]);

        let spain_d4 = pick_balanced_players_for_league(&roster, "Spanish Federation Second Group 1", 5, true, None);
        assert_eq!(spain_d4.selected_ids, vec![EntityId(2)]);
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

    #[test]
    fn pick_clubs_for_league_uses_exact_live_division_and_sorts() {
        let make_club = |id: u32, name: &str, league: Option<&str>, rep: i32| -> Entity {
            let mut fields = BTreeMap::new();
            fields.insert(FieldPath::from("reputation"), FieldValue::I32(rep));
            if let Some(l) = league {
                fields.insert(FieldPath::from("league"), FieldValue::String(l.into()));
            }
            Entity {
                id: EntityId(id),
                kind: EntityKind::Club,
                name: name.into(),
                fields,
            }
        };

        // Live save: Burney & Leeds in Premier League, Leicester relegated to Championship
        let clubs = vec![
            make_club(1, "Leicester", Some("Sky Bet Championship"), 7200),
            make_club(2, "Arsenal", Some("Premier League"), 9000),
            make_club(3, "Burnley", Some("Premier League"), 7100),
            make_club(4, "Liverpool", Some("Premier League"), 9200),
        ];
        let epl = pick_clubs_for_league(&clubs, "Premier League", true);
        assert_eq!(epl, vec![EntityId(4), EntityId(2), EntityId(3)]);
    }

    #[test]
    fn pick_staff_for_club_filters_by_club_and_role_sorted_by_ca() {
        let make_staff = |id: u32, name: &str, club: &str, role: &str, ca: u8| -> Entity {
            let mut fields = BTreeMap::new();
            fields.insert(FieldPath::from("club_name"), FieldValue::String(club.into()));
            fields.insert(FieldPath::from("role"), FieldValue::String(role.into()));
            fields.insert(FieldPath::from("attributes.ca"), FieldValue::U8(ca));
            fields.insert(FieldPath::from("attributes.pa"), FieldValue::U8(ca + 5));
            Entity {
                id: EntityId(id),
                kind: EntityKind::Staff,
                name: name.into(),
                fields,
            }
        };
        let staff = vec![
            make_staff(1, "Pep", "Man City", "Manager", 190),
            make_staff(2, "Assistant", "Man City", "Coach", 160),
            make_staff(3, "Scout A", "Man City", "Scout", 170),
            make_staff(4, "Flick", "Barcelona", "Manager", 180),
        ];
        assert_eq!(pick_staff_for_club(&staff, "Man City", None), vec![EntityId(1), EntityId(3), EntityId(2)]);
        assert_eq!(pick_staff_for_club(&staff, "Man City", Some("Manager")), vec![EntityId(1)]);
    }
}
