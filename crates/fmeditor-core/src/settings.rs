use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettings {
    #[serde(default)]
    pub auto_attach_on_launch: bool,
}

impl AppSettings {
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|p| p.join("fmeditor/settings.toml"))
    }

    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn load_default() -> Self {
        Self::default_path()
            .map(|p| Self::load(&p))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, toml::to_string_pretty(self)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn save_default(&self) -> anyhow::Result<()> {
        let path = Self::default_path()
            .ok_or_else(|| anyhow::anyhow!("no user config directory available"))?;
        self.save(&path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftPreset {
    pub name: String,
    pub league: String,
    pub per_club: usize,
    pub max_ca: u8,
    #[serde(default)]
    pub excluded_clubs: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DraftPresetStore {
    #[serde(default)]
    pub presets: Vec<DraftPreset>,
}

impl DraftPresetStore {
    pub fn default_path() -> Option<PathBuf> {
        dirs::config_dir().map(|p| p.join("fmeditor/draft_presets.toml"))
    }

    pub fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn load_default() -> Self {
        Self::default_path()
            .map(|p| Self::load(&p))
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, toml::to_string_pretty(self)?)?;
        fs::rename(tmp, path)?;
        Ok(())
    }

    pub fn save_default(&self) -> anyhow::Result<()> {
        let path = Self::default_path()
            .ok_or_else(|| anyhow::anyhow!("no user config directory available"))?;
        self.save(&path)
    }

    pub fn upsert(&mut self, preset: DraftPreset) {
        self.presets.retain(|p| !p.name.eq_ignore_ascii_case(&preset.name));
        self.presets.push(preset);
        self.presets.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }

    pub fn delete(&mut self, name: &str) {
        self.presets.retain(|p| !p.name.eq_ignore_ascii_case(name));
    }

    pub fn get(&self, name: &str) -> Option<&DraftPreset> {
        self.presets.iter().find(|p| p.name.eq_ignore_ascii_case(name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_and_draft_presets_roundtrip() {
        let settings = AppSettings { auto_attach_on_launch: true };
        let encoded = toml::to_string_pretty(&settings).unwrap();
        let decoded: AppSettings = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded, settings);

        let mut store = DraftPresetStore::default();
        store.upsert(DraftPreset {
            name: "La Liga Prospects".into(),
            league: "Spanish First Division".into(),
            per_club: 5,
            max_ca: 149,
            excluded_clubs: vec!["Barcelona".into(), "R. Madrid".into()],
        });
        let text = toml::to_string_pretty(&store).unwrap();
        let loaded: DraftPresetStore = toml::from_str(&text).unwrap();
        assert_eq!(loaded, store);
    }
}
