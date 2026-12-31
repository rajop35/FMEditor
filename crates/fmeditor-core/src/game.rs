use serde::{Deserialize, Serialize};
use std::fmt;

/// Supported Football Manager releases.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GameVersion {
    Fm24,
    Fm26,
    Fm27,
}

impl GameVersion {
    pub const ALL: [Self; 3] = [Self::Fm24, Self::Fm26, Self::Fm27];

    pub const fn short_label(self) -> &'static str {
        match self {
            Self::Fm24 => "FM24",
            Self::Fm26 => "FM26",
            Self::Fm27 => "FM27",
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Fm24 => "Football Manager 2024",
            Self::Fm26 => "Football Manager 26",
            Self::Fm27 => "Football Manager 27",
        }
    }

    /// Primary binary holding entity pointer vectors on this release.
    /// FM24 keeps game logic inside `fm.exe`; FM26/FM27 use Unity's `game_plugin.dll`.
    pub const fn module_name(self) -> &'static str {
        match self {
            Self::Fm24 => "fm.exe",
            Self::Fm26 | Self::Fm27 => "game_plugin.dll",
        }
    }

    pub const fn fingerprint_prefix(self) -> &'static str {
        match self {
            Self::Fm24 => "fm24",
            Self::Fm26 => "fm26",
            Self::Fm27 => "fm27",
        }
    }

    pub const fn age_reference_year(self) -> u16 {
        match self {
            Self::Fm24 => 2023,
            Self::Fm26 => 2026,
            Self::Fm27 => 2027,
        }
    }

    pub fn from_hint(text: &str) -> Option<Self> {
        let lower = text.to_ascii_lowercase();
        if lower.contains("football manager 2024")
            || lower.contains("football manager 24")
            || lower.contains("/fm24")
            || lower.contains("\\fm24")
            || lower == "fm24"
        {
            Some(Self::Fm24)
        } else if lower.contains("football manager 2027")
            || lower.contains("football manager 27")
            || lower.contains("/fm27")
            || lower.contains("\\fm27")
            || lower == "fm27"
        {
            Some(Self::Fm27)
        } else if lower.contains("football manager 2026")
            || lower.contains("football manager 26")
            || lower.contains("/fm26")
            || lower.contains("\\fm26")
            || lower == "fm26"
        {
            Some(Self::Fm26)
        } else {
            None
        }
    }
}

impl fmt::Display for GameVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.short_label())
    }
}

/// Confidence level of a game schema's live memory offsets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VerificationTier {
    /// End-to-end verified locally (live R/W enabled by default).
    Verified,
    /// Sourced from upstream open-source layouts but not locally tested against this game build.
    /// Defaults to Read-Only unless the user explicitly opts into experimental writes.
    Experimental,
    /// Unknown or unverified binary; writes are strictly disabled.
    Unverified,
}

impl VerificationTier {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Verified => "VERIFIED",
            Self::Experimental => "EXPERIMENTAL",
            Self::Unverified => "UNVERIFIED",
        }
    }

    pub const fn allows_default_rw(self) -> bool {
        matches!(self, Self::Verified)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn game_version_metadata_and_hints_match() {
        assert_eq!(GameVersion::Fm24.module_name(), "fm.exe");
        assert_eq!(GameVersion::Fm26.module_name(), "game_plugin.dll");
        assert_eq!(GameVersion::Fm27.module_name(), "game_plugin.dll");
        assert_eq!(GameVersion::Fm24.fingerprint_prefix(), "fm24");
        assert_eq!(GameVersion::Fm26.fingerprint_prefix(), "fm26");
        assert_eq!(GameVersion::Fm27.fingerprint_prefix(), "fm27");
        assert_eq!(GameVersion::Fm24.age_reference_year(), 2023);
        assert_eq!(GameVersion::Fm26.age_reference_year(), 2026);
        assert_eq!(GameVersion::Fm27.age_reference_year(), 2027);

        assert_eq!(GameVersion::from_hint("X:\\Games\\Football Manager 2024\\fm.exe"), Some(GameVersion::Fm24));
        assert_eq!(GameVersion::from_hint("/home/u/Games/FOOTBALL MANAGER 2026/fm.exe"), Some(GameVersion::Fm26));
        assert_eq!(GameVersion::from_hint("/home/u/Games/Football Manager 27/fm.exe"), Some(GameVersion::Fm27));
        assert_eq!(GameVersion::from_hint("unknown.exe"), None);

        assert!(VerificationTier::Verified.allows_default_rw());
        assert!(!VerificationTier::Experimental.allows_default_rw());
        assert!(!VerificationTier::Unverified.allows_default_rw());
    }
}
