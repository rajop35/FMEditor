pub mod fm24;
pub mod fm26;
pub mod fm27;

use fmeditor_core::game::{GameVersion, VerificationTier};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldEncoding {
    /// Raw u8 value displayed 1:1 (positions, personality, morale, facilities).
    DirectU8 { max: u8 },
    /// Encoded u8 attribute: `displayed = (raw + 2) / 5`, inverse `raw = displayed * 5 - 2`.
    EncodedU8,
    /// Little-endian u16 (CA, PA, reputations).
    U16 { max: u16 },
    /// Little-endian i32 (balance, transfer budget, wage budget).
    I32,
    /// Little-endian u32 (contract wage, UID).
    U32,
    /// Virtual `age` mapped directly to `dob.year` (`u16`).
    AgeFromDobYear,
}

#[derive(Debug, Clone, Copy)]
pub struct ClubFacilityOffsets {
    pub youth: usize,
    pub training: usize,
    pub medical: usize,
    pub recruitment: usize,
}

#[derive(Debug, Clone, Copy)]
pub struct GameSchema {
    pub version: GameVersion,
    pub build_label: &'static str,
    pub tier: VerificationTier,
    pub rva_players_data: u64,
    pub rva_players_end: u64,
    pub rva_staff_data: u64,
    pub rva_staff_end: u64,
    pub rva_clubs_data: u64,
    pub rva_clubs_end: u64,
    pub player_struct_size: usize,
    pub staff_struct_size: usize,
    pub club_read_size: usize,
    pub age_reference_year: u16,
    pub player_uid_off: usize,
    pub player_ca_off: usize,
    pub player_pa_off: usize,
    pub player_uses_vbptr: bool,
    pub player_flat_hidden_off: Option<usize>,
    pub player_flat_dob_off: Option<usize>,
    pub staff_uid_off: usize,
    pub staff_ca_off: usize,
    pub staff_pa_off: usize,
    pub club_facilities: ClubFacilityOffsets,
    pub player_person_hidden_offsets: &'static [(&'static str, usize)],
    pub player_attr_offsets: &'static [(&'static str, usize, FieldEncoding)],
    pub staff_attr_offsets: &'static [(&'static str, usize, FieldEncoding)],
}

pub fn schema_for(version: GameVersion) -> &'static GameSchema {
    match version {
        GameVersion::Fm24 => &fm24::SCHEMA,
        GameVersion::Fm26 => &fm26::SCHEMA,
        GameVersion::Fm27 => &fm27::SCHEMA,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_schemas_have_no_duplicate_offsets_and_safe_tiers() {
        for version in GameVersion::ALL {
            let s = schema_for(version);
            assert_eq!(s.version, version);
            assert!(s.rva_players_end == s.rva_players_data + 8);
            assert!(s.rva_staff_end == s.rva_staff_data + 8);
            assert!(s.rva_clubs_end == s.rva_clubs_data + 8);

            let mut p_seen = HashSet::new();
            for &(name, off, _) in s.player_attr_offsets {
                assert!(p_seen.insert(off), "{version}: duplicate player offset {off:#x} ({name})");
            }
            let mut st_seen = HashSet::new();
            for &(name, off, _) in s.staff_attr_offsets {
                assert!(st_seen.insert(off), "{version}: duplicate staff offset {off:#x} ({name})");
            }
        }
        assert_eq!(schema_for(GameVersion::Fm26).tier, VerificationTier::Verified);
        assert_eq!(schema_for(GameVersion::Fm24).tier, VerificationTier::Experimental);
        assert_eq!(schema_for(GameVersion::Fm27).tier, VerificationTier::Experimental);
    }
}
