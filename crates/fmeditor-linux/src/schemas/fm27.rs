//! FM27 (`game_plugin.dll`) memory schema — Steam RVAs from `barak14/fm-editor` (`src/fields/fm27/`, GPL-3.0).
//! Marked `Experimental`: defaults to Read-Only until verified by community owners on live FM27 builds.

use super::{fm26, ClubFacilityOffsets, GameSchema};
use fmeditor_core::game::{GameVersion, VerificationTier};

pub static SCHEMA: GameSchema = GameSchema {
    version: GameVersion::Fm27,
    build_label: "FM27 (game_plugin.dll • Steam 27.0)",
    tier: VerificationTier::Experimental,
    rva_players_data: 0x0570_37D0,
    rva_players_end: 0x0570_37D8,
    rva_staff_data: 0x0570_3818,
    rva_staff_end: 0x0570_3820,
    rva_clubs_data: 0x0570_3988,
    rva_clubs_end: 0x0570_3990,
    player_struct_size: 0x440,
    staff_struct_size: 0x240,
    club_read_size: 0x180,
    age_reference_year: 2027,
    player_uid_off: 0x0294,
    player_ca_off: 0x0264,
    player_pa_off: 0x0266,
    player_uses_vbptr: true,
    player_flat_hidden_off: None,
    player_flat_dob_off: None,
    staff_uid_off: 0x010C,
    staff_ca_off: 0x00DA,
    staff_pa_off: 0x00DC,
    club_facilities: ClubFacilityOffsets {
        youth: 0x118,
        training: 0x123,
        medical: 0x124,
        recruitment: 0x125,
    },
    // FM27 inherits FM26's field offset cluster; marked Experimental so writes stay off by default.
    player_person_hidden_offsets: fm26::PLAYER_PERSON_HIDDEN_OFFSETS,
    player_attr_offsets: fm26::PLAYER_ATTR_OFFSETS,
    staff_attr_offsets: fm26::STAFF_ATTR_OFFSETS,
};
