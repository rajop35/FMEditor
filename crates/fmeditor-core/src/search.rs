//! Fast, allocation-light fuzzy + phonetic search index for Players, Clubs, and Staff.
//! Designed to score 37,000+ FM26 entities in a few milliseconds on every keystroke.

use crate::model::{Entity, EntityId, FieldValue};

/// ASCII folding for diacritics so `atletico` matches `Atlético` and `munchen` matches `München`.
pub fn fold_ascii(input: &str) -> String {
    input
        .chars()
        .map(|ch| match ch {
            'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' | 'À' | 'Á' | 'Â' | 'Ã' | 'Ä' | 'Å' => 'a',
            'ç' | 'ć' | 'č' | 'Ç' | 'Ć' | 'Č' => 'c',
            'ď' | 'đ' | 'Ď' | 'Đ' => 'd',
            'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ě' | 'ę' | 'È' | 'É' | 'Ê' | 'Ë' => 'e',
            'ğ' | 'Ğ' => 'g',
            'ì' | 'í' | 'î' | 'ï' | 'ī' | 'į' | 'ı' | 'Ì' | 'Í' | 'Î' | 'Ï' | 'İ' => 'i',
            'ł' | 'Ł' => 'l',
            'ñ' | 'ń' | 'ň' | 'Ñ' | 'Ń' | 'Ň' => 'n',
            'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' | 'Ò' | 'Ó' | 'Ô' | 'Õ' | 'Ö' | 'Ø' => 'o',
            'ř' | 'Ř' => 'r',
            'ş' | 'ś' | 'š' | 'Ş' | 'Ś' | 'Š' | 'ß' => 's',
            'ţ' | 'ť' | 'Ţ' | 'Ť' => 't',
            'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' | 'Ù' | 'Ú' | 'Û' | 'Ü' => 'u',
            'ý' | 'ÿ' | 'Ý' => 'y',
            'ž' | 'ź' | 'ż' | 'Ž' | 'Ź' | 'Ż' => 'z',
            other => other.to_ascii_lowercase(),
        })
        .collect()
}

/// Collapses common spelling/phonetic variations (e.g. `mbappe`/`mbape`, `haaland`/`haland`,
/// `busquets`/`buskets`, `de bruyne`/`de bruine`, `c`/`s`/`k`/`q`).
pub fn phonetic_skeleton(folded: &str) -> String {
    let bytes = folded.as_bytes();
    let mut out = String::with_capacity(folded.len());
    let mut i = 0;
    let mut prev = '\0';
    while i < bytes.len() {
        let b = bytes[i];
        let next = bytes.get(i + 1).copied().unwrap_or(0);
        let mapped = if b == b'q' && next == b'u' {
            i += 1;
            'k'
        } else if b == b'p' && next == b'h' {
            i += 1;
            'f'
        } else if b == b'c' && next == b'k' {
            i += 1;
            'k'
        } else if b == b's' && next == b'c' && matches!(bytes.get(i + 2).copied(), Some(b'e' | b'i')) {
            i += 1;
            's'
        } else {
            match b {
                b'a'..=b'z' | b'0'..=b'9' => match b {
                    b'q' => 'k',
                    b'c' => {
                        if matches!(next, b'e' | b'i' | b'y') {
                            's'
                        } else {
                            'k'
                        }
                    }
                    b'z' => 's',
                    b'w' => 'v',
                    b'y' => 'i',
                    other => other as char,
                },
                b' ' | b'-' | b'\'' => ' ',
                _ => {
                    i += 1;
                    continue;
                }
            }
        };
        if mapped != prev || mapped == ' ' {
            out.push(mapped);
            prev = mapped;
        }
        i += 1;
    }
    out
}

/// 26-bit ASCII letter bitmask for O(1) rejection of unrelated tokens.
fn letter_mask(s: &str) -> u32 {
    let mut mask = 0u32;
    for b in s.bytes() {
        if b.is_ascii_lowercase() {
            mask |= 1u32 << (b - b'a');
        }
    }
    mask
}

/// Common football nickname/shorthand aliases.
fn expand_alias(query: &str) -> Option<&'static str> {
    Some(match query {
        "barca" | "fcb" => "barcelona",
        "atleti" | "atm" => "atletico",
        "psg" => "paris saint-germain",
        "spurs" | "thfc" => "tottenham",
        "man utd" | "manutd" | "mufc" | "united" => "manchester united",
        "man city" | "mancity" | "mcfc" => "manchester city",
        "bayern" => "bayern munchen",
        "bvb" | "dortmund" => "borussia dortmund",
        "juve" => "juventus",
        "inter" => "internazionale",
        "rm" | "real" => "real madrid",
        "gunners" | "afc" => "arsenal",
        "lfc" => "liverpool",
        "cfc" => "chelsea",
        "cr7" => "cristiano ronaldo",
        "lm10" => "lionel messi",
        _ => return None,
    })
}

/// Bounded Damerau-Levenshtein distance using fixed stack arrays (zero heap allocations).
/// Returns `Some(dist)` if `dist <= max_dist`, else `None`.
fn bounded_damerau(a: &[u8], b: &[u8], max_dist: usize) -> Option<usize> {
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > max_dist {
        return None;
    }
    if n > 48 || m > 48 {
        return None;
    }
    let mut prev2 = [0u8; 49];
    let mut prev1 = [0u8; 49];
    let mut curr = [0u8; 49];
    for j in 0..=m {
        prev1[j] = j as u8;
    }
    for i in 1..=n {
        curr[0] = i as u8;
        let mut row_min = curr[0];
        for j in 1..=m {
            let cost = u8::from(a[i - 1] != b[j - 1]);
            let mut val = (prev1[j] + 1)
                .min(curr[j - 1] + 1)
                .min(prev1[j - 1] + cost);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                val = val.min(prev2[j - 2] + 1);
            }
            curr[j] = val;
            if val < row_min {
                row_min = val;
            }
        }
        if usize::from(row_min) > max_dist {
            return None;
        }
        prev2[..=m].copy_from_slice(&prev1[..=m]);
        prev1[..=m].copy_from_slice(&curr[..=m]);
    }
    let dist = usize::from(prev1[m]);
    (dist <= max_dist).then_some(dist)
}

fn is_subsequence(needle: &[u8], haystack: &[u8]) -> bool {
    let mut i = 0usize;
    for &h in haystack {
        if i < needle.len() && needle[i] == h {
            i += 1;
        }
    }
    i == needle.len()
}

struct IndexedEntity {
    id: EntityId,
    folded: String,
    skeleton: String,
    tokens: Vec<(String, String, u32)>, // (folded, skeleton, letter_mask)
    mask: u32,
    popularity: i32,
}

pub struct SearchIndex {
    entries: Vec<IndexedEntity>,
}

impl SearchIndex {
    pub fn build(entities: &[Entity]) -> Self {
        let mut entries = Vec::with_capacity(entities.len());
        for entity in entities {
            let mut combined = entity.name.clone();
            if let Some(FieldValue::String(nat)) = entity.field("nationality") {
                if !nat.is_empty() {
                    combined.push(' ');
                    combined.push_str(nat);
                }
            }
            let folded = fold_ascii(&combined);
            let skeleton = phonetic_skeleton(&folded);
            let mask = letter_mask(&folded);
            let tokens = folded
                .split(|c: char| !c.is_alphanumeric())
                .filter(|t| !t.is_empty())
                .map(|t| {
                    let sk = phonetic_skeleton(t);
                    let m = letter_mask(t);
                    (t.to_owned(), sk, m)
                })
                .collect();
            let popularity = entity
                .field("attributes.ca")
                .and_then(FieldValue::as_f64)
                .map(|v| v as i32)
                .or_else(|| {
                    entity
                        .field("finances.balance")
                        .and_then(FieldValue::as_f64)
                        .map(|v| (v / 1_000_000.0).clamp(0.0, 200.0) as i32)
                })
                .unwrap_or(0);
            entries.push(IndexedEntity {
                id: entity.id,
                folded,
                skeleton,
                tokens,
                mask,
                popularity,
            });
        }
        Self { entries }
    }

    /// Returns up to `limit` best matching `EntityId`s ordered by relevance, then popularity.
    pub fn search(&self, raw_query: &str, limit: usize) -> Vec<EntityId> {
        let trimmed = raw_query.trim();
        if trimmed.is_empty() {
            return self.entries.iter().take(limit).map(|e| e.id).collect();
        }

        let q_folded = fold_ascii(trimmed);
        let q_effective = expand_alias(&q_folded)
            .map(str::to_owned)
            .unwrap_or(q_folded);
        let q_skel = phonetic_skeleton(&q_effective);
        let q_mask = letter_mask(&q_effective);
        let q_tokens: Vec<(String, String, u32)> = q_effective
            .split(|c: char| !c.is_alphanumeric())
            .filter(|t| !t.is_empty())
            .map(|t| (t.to_owned(), phonetic_skeleton(t), letter_mask(t)))
            .collect();

        if q_tokens.is_empty() {
            return self.entries.iter().take(limit).map(|e| e.id).collect();
        }

        let mut scored: Vec<(i32, EntityId)> = Vec::new();
        for entry in &self.entries {
            if let Some(score) = score_entry(entry, &q_effective, &q_skel, q_mask, &q_tokens) {
                scored.push((score + entry.popularity.min(180) / 3, entry.id));
            }
        }
        scored.sort_unstable_by(|a, b| b.0.cmp(&a.0));
        scored.into_iter().take(limit).map(|(_, id)| id).collect()
    }
}

fn score_entry(
    entry: &IndexedEntity,
    q_folded: &str,
    q_skel: &str,
    q_mask: u32,
    q_tokens: &[(String, String, u32)],
) -> Option<i32> {
    // Ultra-fast exact / prefix / substring path
    if entry.folded == q_folded {
        return Some(1000);
    }
    if entry.folded.starts_with(q_folded) {
        return Some(920);
    }
    if entry.tokens.iter().any(|(t, _, _)| t == q_folded) {
        return Some(900);
    }
    if entry.tokens.iter().any(|(t, _, _)| t.starts_with(q_folded)) {
        return Some(860);
    }
    if entry.folded.contains(q_folded) {
        return Some(800);
    }
    if q_skel.len() >= 3 && entry.skeleton.contains(q_skel) {
        return Some(760);
    }

    // Fast bitmask pre-filter: allow up to 2 missing letters for fuzzy typo tolerance.
    let missing_letters = (q_mask & !entry.mask).count_ones();
    if missing_letters > 2 {
        return None;
    }

    // Per-token fuzzy + phonetic match (handles `buscets` -> `busquets`, `mbape` -> `mbappe`,
    // `sergo buscets` -> `sergio busquets`, `atletco mdrd` -> `atletico madrid`).
    let mut total = 0i32;
    for (qt, qsk, qm) in q_tokens {
        let max_dist = match qt.len() {
            0..=2 => 0,
            3..=4 => 1,
            5..=8 => 2,
            _ => 3,
        };
        let mut best = None;
        for (et, esk, em) in &entry.tokens {
            if et == qt {
                best = Some(400);
                break;
            }
            if et.starts_with(qt.as_str()) {
                best = Some(best.unwrap_or(0).max(340));
                continue;
            }
            if qsk.len() >= 3 && (esk == qsk || esk.starts_with(qsk.as_str())) {
                best = Some(best.unwrap_or(0).max(320));
                continue;
            }
            if max_dist > 0 && (*qm & !*em).count_ones() <= max_dist as u32 {
                // Compare both raw folded and phonetic skeleton for maximum typo resilience.
                let d1 = bounded_damerau(qt.as_bytes(), et.as_bytes(), max_dist);
                let d2 = if qsk.len() >= 3 {
                    bounded_damerau(qsk.as_bytes(), esk.as_bytes(), max_dist)
                } else {
                    None
                };
                if let Some(d) = match (d1, d2) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (Some(a), None) => Some(a),
                    (None, Some(b)) => Some(b),
                    (None, None) => None,
                } {
                    let s = 300 - (d as i32 * 55);
                    best = Some(best.unwrap_or(0).max(s));
                }
            }
            if best.is_none() && qt.len() >= 4 && is_subsequence(qt.as_bytes(), et.as_bytes()) {
                best = Some(140);
            }
        }
        total += best?;
    }
    Some(total / q_tokens.len() as i32 + 250)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{EntityKind, FieldPath};

    fn ent(id: u32, kind: EntityKind, name: &str, ca: i32) -> Entity {
        Entity {
            id: EntityId(id),
            kind,
            name: name.into(),
            fields: [(FieldPath::from("attributes.ca"), FieldValue::I32(ca))].into(),
        }
    }

    #[test]
    fn fuzzy_and_phonetic_search_catches_real_typos() {
        let items = vec![
            ent(1, EntityKind::Player, "Sergio Busquets Burgos", 145),
            ent(2, EntityKind::Player, "Kylian Mbappé", 190),
            ent(3, EntityKind::Player, "Erling Haaland", 188),
            ent(4, EntityKind::Player, "Robert Lewandowski", 160),
            ent(5, EntityKind::Club, "Barcelona", 0),
            ent(6, EntityKind::Club, "Atlético de Madrid", 0),
            ent(7, EntityKind::Club, "FC Bayern München", 0),
        ];
        let idx = SearchIndex::build(&items);

        assert_eq!(idx.search("buscets", 3)[0], EntityId(1));
        assert_eq!(idx.search("buskets", 3)[0], EntityId(1));
        assert_eq!(idx.search("mbape", 3)[0], EntityId(2));
        assert_eq!(idx.search("haland", 3)[0], EntityId(3));
        assert_eq!(idx.search("lewandoski", 3)[0], EntityId(4));
        assert_eq!(idx.search("barca", 3)[0], EntityId(5));
        assert_eq!(idx.search("atletico", 3)[0], EntityId(6));
        assert_eq!(idx.search("bayern munchen", 3)[0], EntityId(7));
    }
}
