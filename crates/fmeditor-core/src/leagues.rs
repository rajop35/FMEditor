//! Built-in League → Club classifier for fast `League -> Club -> Player` browsing.
//!
//! Note: FM26's native competition-table pointer on clubs is not yet mapped in open-source
//! schemas, so top-5 European leagues (plus Demo clubs) are classified here using exact/folded
//! club names, and every remaining live club is kept accessible under `"Other Clubs"`.

use crate::search::fold_ascii;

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

#[cfg(test)]
mod tests {
    use super::*;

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
