use crate::pe::Pe64Info;
use fmeditor_core::game::GameVersion;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Profile {
    pub name: String,
    pub game: String,
    pub module: String,
    pub status: String,
    pub version: String,
    pub timestamp: u32,
    pub size_of_image: u32,
    #[serde(default)]
    pub witnesses: Vec<Witness>,
    #[serde(default)]
    pub signatures: Vec<Signature>,
    #[serde(default)]
    pub tables: toml::Table,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Witness {
    pub name: String,
    pub rva: u32,
    #[serde(rename = "type")]
    pub value_type: String,
    pub width: u8,
    pub expected: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Signature {
    pub name: String,
    pub pattern: String,
    pub section: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WitnessResult {
    pub name: String,
    pub passed: bool,
    pub actual: Option<u64>,
    pub reason: Option<String>,
}

fn sign_extend(raw: u64, width: u8) -> i64 {
    match width {
        1 => (raw as u8) as i8 as i64,
        2 => (raw as u16) as i16 as i64,
        4 => (raw as u32) as i32 as i64,
        _ => raw as i64,
    }
}

impl Profile {
    pub fn load(path: &Path) -> anyhow::Result<Self> {
        Ok(toml::from_str(&fs::read_to_string(path)?)?)
    }

    pub fn is_version_match(&self, info: &Pe64Info) -> bool {
        self.is_version_match_for(info, GameVersion::Fm26)
    }

    pub fn is_version_match_for(&self, info: &Pe64Info, game: GameVersion) -> bool {
        let version_ok = match info.product_version.as_deref() {
            Some(ver) if !ver.is_empty() => !self.version.is_empty() && self.version == ver,
            _ => true,
        };
        self.status.eq_ignore_ascii_case("verified")
            && self.game == game.display_name()
            && self.module.eq_ignore_ascii_case(game.module_name())
            && self.timestamp != 0
            && self.size_of_image != 0
            && self.timestamp == info.time_date_stamp
            && self.size_of_image == info.size_of_image
            && version_ok
    }

    pub fn validate_witnesses(
        &self,
        info: &Pe64Info,
        base: u64,
        mut read: impl FnMut(u64, u8) -> anyhow::Result<u64>,
    ) -> Vec<WitnessResult> {
        self.witnesses
            .iter()
            .map(|witness| {
                if !self.is_version_match(info) {
                    return WitnessResult {
                        name: witness.name.clone(),
                        passed: false,
                        actual: None,
                        reason: Some("profile status or module version does not match".into()),
                    };
                }
                if !matches!(
                    (witness.value_type.as_str(), witness.width),
                    ("u8", 1)
                        | ("u16", 2)
                        | ("u32", 4)
                        | ("u64", 8)
                        | ("i8", 1)
                        | ("i16", 2)
                        | ("i32", 4)
                        | ("i64", 8)
                ) || witness
                    .rva
                    .checked_add(u32::from(witness.width))
                    .is_none_or(|end| end > info.size_of_image)
                {
                    return WitnessResult {
                        name: witness.name.clone(),
                        passed: false,
                        actual: None,
                        reason: Some("witness width or RVA is outside the module image".into()),
                    };
                }
                match base
                    .checked_add(u64::from(witness.rva))
                    .ok_or_else(|| anyhow::anyhow!("witness address overflow"))
                    .and_then(|address| read(address, witness.width))
                {
                    Ok(actual) => {
                        let passed = if witness.value_type.starts_with('i') {
                            sign_extend(actual, witness.width) == witness.expected
                        } else {
                            actual == witness.expected as u64
                        };
                        WitnessResult {
                            name: witness.name.clone(),
                            passed,
                            actual: Some(actual),
                            reason: (!passed)
                                .then(|| "value differs from expected witness".into()),
                        }
                    }
                    Err(error) => WitnessResult {
                        name: witness.name.clone(),
                        passed: false,
                        actual: None,
                        reason: Some(error.to_string()),
                    },
                }
            })
            .collect()
    }

    pub fn bundled_and_user_profiles() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        let candidates = [
            Some(PathBuf::from("profiles/fm26-template.toml")),
            std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|p| p.join("profiles/fm26-template.toml"))),
            Some(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles/fm26-template.toml")),
        ];
        for candidate in candidates.into_iter().flatten() {
            if candidate.exists() && !paths.contains(&candidate) {
                paths.push(candidate);
                break;
            }
        }
        if let Some(config) = dirs::config_dir() {
            let dir = config.join("fmeditor/profiles");
            if let Ok(entries) = fs::read_dir(dir) {
                paths.extend(
                    entries
                        .filter_map(Result::ok)
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|ext| ext == "toml")),
                );
            }
        }
        paths
    }

    pub fn skeleton_from_pe(info: &Pe64Info, label: &str) -> String {
        Self::skeleton_from_pe_for(info, GameVersion::Fm26, label)
    }

    pub fn skeleton_from_pe_for(info: &Pe64Info, game: GameVersion, label: &str) -> String {
        format!(
            r#"# Generated unverified skeleton profile — fill in independently verified RVAs before setting status = "verified".
name = "{label}"
game = "{game_name}"
module = "{module_name}"
status = "unverified"
version = "{version}"
timestamp = {timestamp}
size_of_image = {size}

[[witnesses]]
name = "replace-with-verified-witness"
rva = 0
type = "u32"
width = 4
expected = 0
"#,
            game_name = game.display_name(),
            module_name = game.module_name(),
            version = info.product_version.clone().unwrap_or_default(),
            timestamp = info.time_date_stamp,
            size = info.size_of_image,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verified_profile() -> Profile {
        Profile {
            name: "test".into(),
            game: "Football Manager 26".into(),
            module: "game_plugin.dll".into(),
            status: "verified".into(),
            version: "1.2.3.4".into(),
            timestamp: 123,
            size_of_image: 0x5000,
            witnesses: vec![Witness {
                name: "test witness".into(),
                rva: 0x100,
                value_type: "u32".into(),
                width: 4,
                expected: 0x1234,
            }],
            signatures: vec![],
            tables: toml::Table::new(),
        }
    }

    #[test]
    fn unverified_profiles_cannot_pass_witnesses() {
        let profile: Profile =
            toml::from_str(include_str!("../../../profiles/fm26-template.toml")).unwrap();
        let info = Pe64Info {
            size_of_image: 0,
            time_date_stamp: 0,
            sections: vec![],
            product_version: Some(String::new()),
        };
        let results = profile.validate_witnesses(&info, 0x1000, |_, _| Ok(0));
        assert_eq!(results.len(), 1);
        assert!(!results[0].passed);
    }

    #[test]
    fn verified_profile_requires_exact_version_and_witness_match() {
        let profile = verified_profile();
        let info = Pe64Info {
            size_of_image: 0x5000,
            time_date_stamp: 123,
            sections: vec![],
            product_version: Some("1.2.3.4".into()),
        };
        let passed = profile.validate_witnesses(&info, 0x1000, |address, width| {
            assert_eq!(address, 0x1100);
            assert_eq!(width, 4);
            Ok(0x1234)
        });
        assert!(passed[0].passed);
        assert!(
            !profile.validate_witnesses(
                &Pe64Info {
                    time_date_stamp: 456,
                    ..info.clone()
                },
                0x1000,
                |_, _| Ok(0x1234)
            )[0]
            .passed
        );
        assert!(!profile.validate_witnesses(&info, 0x1000, |_, _| Ok(0x5678))[0].passed);
    }

    #[test]
    fn signed_witnesses_sign_extend_properly() {
        let mut profile = verified_profile();
        profile.witnesses = vec![Witness {
            name: "signed i8".into(),
            rva: 0x10,
            value_type: "i8".into(),
            width: 1,
            expected: -5,
        }];
        let info = Pe64Info {
            size_of_image: 0x5000,
            time_date_stamp: 123,
            sections: vec![],
            product_version: Some("1.2.3.4".into()),
        };
        let ok = profile.validate_witnesses(&info, 0x1000, |_, _| Ok(0xFB));
        assert!(ok[0].passed);
        let bad = profile.validate_witnesses(&info, 0x1000, |_, _| Ok(0x05));
        assert!(!bad[0].passed);
    }

    #[test]
    fn matches_by_timestamp_and_size_when_pe_has_no_version_resource() {
        let mut profile = verified_profile();
        profile.version = String::new();
        let no_ver = Pe64Info {
            size_of_image: 0x5000,
            time_date_stamp: 123,
            sections: vec![],
            product_version: None,
        };
        assert!(profile.is_version_match(&no_ver));
        let with_ver = Pe64Info {
            product_version: Some("1.2.3.4".into()),
            ..no_ver
        };
        // When the DLL *does* advertise a product version, an empty profile version must still fail.
        assert!(!profile.is_version_match(&with_ver));
    }
}
