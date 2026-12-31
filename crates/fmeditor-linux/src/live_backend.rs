use crate::{
    discovery::ProcessCandidate,
    maps::MapRegion,
    memory::{read_memory, write_memory},
    pe::Pe64Info,
    profile::{Profile, WitnessResult},
};
use fmeditor_core::{
    backend::{AttachmentInfo, BackendError, BackendMode, Diagnostic, GameBackend},
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
};
use std::collections::BTreeMap;

#[derive(Debug, Clone)]
pub struct VerifiedWrite {
    pub address: u64,
    pub expected: Vec<u8>,
    pub replacement: Vec<u8>,
}

pub struct LiveFm26Backend {
    candidate: ProcessCandidate,
    diagnostics: Vec<Diagnostic>,
}

impl LiveFm26Backend {
    pub fn new(candidate: ProcessCandidate) -> Self {
        let mut diagnostics = crate::env_check::diagnostics(Some(candidate.pid));
        diagnostics.push(Diagnostic {
            severity: "warning".into(),
            message: "Live entity-table decoding is unavailable until a community profile supplies verified table mappings.".into(),
            remediation: Some("Use Demo mode; do not enable writes or assume any entity offsets.".into()),
        });
        Self { candidate, diagnostics }
    }

    fn unavailable<T>(&self) -> Result<T, BackendError> {
        Err(BackendError::Other("FM26 entity-table mappings are not verified; live values are unavailable.".into()))
    }
}

impl GameBackend for LiveFm26Backend {
    fn mode(&self) -> BackendMode { BackendMode::LiveReadOnly }

    fn attachment(&self) -> Option<AttachmentInfo> {
        let info = self.candidate.plugin_info.as_ref();
        Some(AttachmentInfo {
            pid: Some(self.candidate.pid),
            process_name: self.candidate.executable.file_name().map(|name| name.to_string_lossy().into_owned()),
            module_path: self.candidate.plugin_path.as_ref().map(|path| path.display().to_string()),
            image_size: info.map(|pe| pe.size_of_image),
            timestamp: info.map(|pe| pe.time_date_stamp),
            product_version: info.and_then(|pe| pe.product_version.clone()),
        })
    }

    fn diagnostics(&self) -> Vec<Diagnostic> { self.diagnostics.clone() }

    fn list_entities(&self, _kind: EntityKind) -> Result<Vec<Entity>, BackendError> { self.unavailable() }

    fn get_entity(&self, _id: EntityId) -> Result<Entity, BackendError> { self.unavailable() }

    fn read_fields(&self, _id: EntityId, _fields: &[FieldPath]) -> Result<BTreeMap<FieldPath, FieldValue>, BackendError> { self.unavailable() }

    fn apply_changes(&self, _id: EntityId, _expected: &BTreeMap<FieldPath, FieldValue>, _changes: &BTreeMap<FieldPath, FieldValue>) -> Result<(), BackendError> {
        Err(BackendError::ReadOnly(BackendMode::LiveReadOnly))
    }

    fn apply_batch(&self, _changes: &BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)>) -> Result<(), BackendError> {
        Err(BackendError::ReadOnly(BackendMode::LiveReadOnly))
    }
}

#[derive(Debug, Clone)]
pub struct LiveWriteGate {
    pid: u32,
    module_base: u64,
    info: Pe64Info,
    profile: Profile,
    witness_results: Vec<WitnessResult>,
    mapped_regions: Vec<MapRegion>,
}

impl LiveWriteGate {
    pub fn from_candidate(candidate: &ProcessCandidate, profile: Profile) -> anyhow::Result<Self> {
        anyhow::ensure!(candidate.pid != 0, "invalid target process ID");
        let plugin_path = candidate.plugin_path.as_ref().ok_or_else(|| anyhow::anyhow!("game_plugin.dll was not found in the target process"))?;
        anyhow::ensure!(plugin_path.file_name().is_some_and(|name| name.to_string_lossy().eq_ignore_ascii_case("game_plugin.dll")), "target module is not game_plugin.dll");
        let info = candidate.plugin_info.clone().ok_or_else(|| anyhow::anyhow!("game_plugin.dll PE64 metadata is unavailable"))?;
        let module_base = candidate.module_base.ok_or_else(|| anyhow::anyhow!("game_plugin.dll image base was not mapped"))?;
        anyhow::ensure!(!candidate.image_regions.is_empty(), "game_plugin.dll image mappings were not found");
        anyhow::ensure!(profile.is_version_match(&info), "profile does not match the discovered FM26 module");
        let witness_results = profile.validate_witnesses(&info, module_base, |address, width| {
            let bytes = read_memory(candidate.pid, address, usize::from(width))?;
            let mut value = [0u8; 8];
            value[..bytes.len()].copy_from_slice(&bytes);
            Ok(u64::from_le_bytes(value))
        });
        Ok(Self {
            pid: candidate.pid,
            module_base,
            info,
            profile,
            witness_results,
            mapped_regions: candidate.image_regions.clone(),
        })
    }

    pub fn write_enabled(&self) -> bool {
        !self.witness_results.is_empty()
            && self.profile.is_version_match(&self.info)
            && self.witness_results.iter().all(|w| w.passed)
    }

    pub fn witness_results(&self) -> &[WitnessResult] { &self.witness_results }

    pub fn profile_name(&self) -> &str { &self.profile.name }

    pub fn apply_atomic(&self, writes: &[VerifiedWrite]) -> anyhow::Result<()> {
        anyhow::ensure!(self.write_enabled(), "live writes are locked: profile version and all runtime witnesses must match");
        let mut originals = Vec::with_capacity(writes.len());
        let image_end = self.module_base.checked_add(u64::from(self.info.size_of_image)).ok_or_else(|| anyhow::anyhow!("module image range overflow"))?;
        for write in writes {
            anyhow::ensure!(!write.replacement.is_empty() && write.expected.len() == write.replacement.len(), "write expected and replacement lengths must match and be nonzero");
            let write_end = write.address.checked_add(write.replacement.len() as u64).ok_or_else(|| anyhow::anyhow!("write address overflow"))?;
            anyhow::ensure!(write.address >= self.module_base && write_end <= image_end, "write lies outside verified game_plugin.dll image");
            anyhow::ensure!(self.mapped_regions.iter().any(|region| region.writable() && write.address >= region.start && write_end <= region.end), "write does not fit inside a writable game_plugin.dll mapping");
            let original = read_memory(self.pid, write.address, write.replacement.len())?;
            anyhow::ensure!(original == write.expected, "pre-write verification failed at {:#x}", write.address);
            originals.push((write.address, original));
        }
        for (index, write) in writes.iter().enumerate() {
            if let Err(error) = write_memory(self.pid, write.address, &write.replacement) {
                for (rollback_address, original) in originals[..=index].iter().rev() {
                    if let Err(rollback_error) = write_memory(self.pid, *rollback_address, original) {
                        anyhow::bail!("write failed ({error}); rollback at {rollback_address:#x} also failed ({rollback_error})");
                    }
                }

                return Err(error.into());
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discovery::Launcher;
    use std::path::PathBuf;

    fn candidate() -> ProcessCandidate {
        ProcessCandidate {
            pid: std::process::id(),
            executable: PathBuf::from("fm.exe"),
            command_line: "fm.exe".into(),
            launcher: Launcher::Unknown,
            wine_prefix: None,
            plugin_path: Some(PathBuf::from("/game/fm_Data/Plugins/x86_64/game_plugin.dll")),
            plugin_info: Some(Pe64Info { size_of_image: 0x1000, time_date_stamp: 1, sections: vec![], product_version: Some("1.0".into()) }),
            module_base: Some(0x1000),
            image_regions: vec![MapRegion { start: 0x1000, end: 0x2000, permissions: "rw-p".into(), offset: 0, path: None }],
            game_version: Some(fmeditor_core::game::GameVersion::Fm26),
        }
    }

    #[test]
    fn discovered_backend_is_read_only_without_verified_table_mappings() {
        let backend = LiveFm26Backend::new(candidate());
        assert_eq!(backend.mode(), BackendMode::LiveReadOnly);
        assert!(backend.list_entities(EntityKind::Player).is_err());
        assert!(backend.apply_batch(&BTreeMap::new()).is_err());
        assert!(backend.attachment().unwrap().module_path.unwrap().ends_with("game_plugin.dll"));
    }

    #[test]
    fn unverified_profile_cannot_construct_write_gate() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../profiles/fm26-template.toml");
        let profile = Profile::load(&path).unwrap();
        assert!(LiveWriteGate::from_candidate(&candidate(), profile).is_err());
    }
}
