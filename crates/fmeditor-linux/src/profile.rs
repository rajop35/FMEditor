use crate::pe::Pe64Info;
use serde::{Deserialize, Serialize};
use std::{fs, path::{Path, PathBuf}};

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
    pub expected: u64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Signature { pub name: String, pub pattern: String, pub section: String }

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WitnessResult { pub name: String, pub passed: bool, pub actual: Option<u64>, pub reason: Option<String> }

impl Profile {
    pub fn load(path: &Path) -> anyhow::Result<Self> { Ok(toml::from_str(&fs::read_to_string(path)?)?) }

    pub fn is_version_match(&self, info: &Pe64Info) -> bool {
        self.status.eq_ignore_ascii_case("verified")
            && self.game == "Football Manager 26"
            && self.module.eq_ignore_ascii_case("game_plugin.dll")
            && !self.version.is_empty()
            && self.timestamp != 0
            && self.size_of_image != 0
            && self.timestamp == info.time_date_stamp
            && self.size_of_image == info.size_of_image
            && self.version == info.product_version.clone().unwrap_or_default()
    }

    pub fn validate_witnesses(&self, info: &Pe64Info, base: u64, mut read: impl FnMut(u64, u8) -> anyhow::Result<u64>) -> Vec<WitnessResult> {
        self.witnesses.iter().map(|witness| {
            if !self.is_version_match(info) {
                return WitnessResult { name: witness.name.clone(), passed: false, actual: None, reason: Some("profile status or module version does not match".into()) };
            }
            if !matches!((witness.value_type.as_str(), witness.width), ("u8", 1) | ("u16", 2) | ("u32", 4) | ("u64", 8) | ("i8", 1) | ("i16", 2) | ("i32", 4) | ("i64", 8))
                || witness.rva.checked_add(u32::from(witness.width)).is_none_or(|end| end > info.size_of_image)
            {
                return WitnessResult { name: witness.name.clone(), passed: false, actual: None, reason: Some("witness width or RVA is outside the module image".into()) };
            }
            match base.checked_add(u64::from(witness.rva)).ok_or_else(|| anyhow::anyhow!("witness address overflow")).and_then(|address| read(address, witness.width)) {
                Ok(actual) => WitnessResult { name: witness.name.clone(), passed: actual == witness.expected, actual: Some(actual), reason: (actual != witness.expected).then(|| "value differs from expected witness".into()) },
                Err(error) => WitnessResult { name: witness.name.clone(), passed: false, actual: None, reason: Some(error.to_string()) },
            }
        }).collect()
    }

    pub fn bundled_and_user_profiles() -> Vec<PathBuf> {
        let mut paths = Vec::new();
        paths.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles/fm26-template.toml"));
        if let Some(config) = dirs::config_dir() {
            let dir = config.join("fmeditor/profiles");
            if let Ok(entries) = fs::read_dir(dir) { paths.extend(entries.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.extension().is_some_and(|ext| ext == "toml"))); }
        }
        paths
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
            witnesses: vec![Witness { name: "test witness".into(), rva: 0x100, value_type: "u32".into(), width: 4, expected: 0x1234 }],
            signatures: vec![],
            tables: toml::Table::new(),
        }
    }

    #[test]
    fn unverified_profiles_cannot_pass_witnesses() {
        let profile: Profile = toml::from_str(include_str!("../../../profiles/fm26-template.toml")).unwrap();
        let info = Pe64Info { size_of_image: 0, time_date_stamp: 0, sections: vec![], product_version: Some(String::new()) };
        let results = profile.validate_witnesses(&info, 0x1000, |_, _| Ok(0));
        assert_eq!(results.len(), 1);
        assert!(!results[0].passed);
    }

    #[test]
    fn verified_profile_requires_exact_version_and_witness_match() {
        let profile = verified_profile();
        let info = Pe64Info { size_of_image: 0x5000, time_date_stamp: 123, sections: vec![], product_version: Some("1.2.3.4".into()) };
        let passed = profile.validate_witnesses(&info, 0x1000, |address, width| {
            assert_eq!(address, 0x1100);
            assert_eq!(width, 4);
            Ok(0x1234)
        });
        assert!(passed[0].passed);
        assert!(!profile.validate_witnesses(&Pe64Info { time_date_stamp: 456, ..info.clone() }, 0x1000, |_, _| Ok(0x1234))[0].passed);
        assert!(!profile.validate_witnesses(&info, 0x1000, |_, _| Ok(0x5678))[0].passed);
    }
}
