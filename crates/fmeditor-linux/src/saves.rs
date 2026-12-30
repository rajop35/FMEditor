use chrono::{DateTime, Utc};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveFileInfo {
    pub path: PathBuf,
    pub name: String,
    pub size_bytes: u64,
    pub modified: Option<DateTime<Utc>>,
    pub fingerprint: String,
    pub source_hint: String,
}

impl SaveFileInfo {
    pub fn size_human(&self) -> String {
        let bytes = self.size_bytes as f64;
        if bytes >= 1_048_576.0 {
            format!("{:.1} MB", bytes / 1_048_576.0)
        } else if bytes >= 1024.0 {
            format!("{:.1} KB", bytes / 1024.0)
        } else {
            format!("{} B", self.size_bytes)
        }
    }
}

/// Fast 64-bit FNV-1a fingerprint across file size + head 64 KiB + tail 64 KiB.
/// Avoids reading huge 100MB+ saves fully into RAM while detecting save changes reliably.
pub fn fingerprint_save(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(&size.to_le_bytes());

    let mut buf = vec![0u8; 65_536.min(size as usize)];
    if !buf.is_empty() {
        let n = file.read(&mut buf)?;
        feed(&buf[..n]);
    }
    if size > 65_536 {
        let tail_len = 65_536.min((size - 65_536) as usize);
        let mut tail = vec![0u8; tail_len];
        file.seek(SeekFrom::End(-(tail_len as i64)))?;
        let n = file.read(&mut tail)?;
        feed(&tail[..n]);
    }
    Ok((size, format!("fm26-{hash:016x}")))
}

pub fn inspect_save(path: &Path, source_hint: impl Into<String>) -> Option<SaveFileInfo> {
    if !path.is_file() {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().into_owned();
    let meta = fs::metadata(path).ok()?;
    let modified = meta.modified().ok().map(DateTime::<Utc>::from);
    let (size_bytes, fingerprint) = fingerprint_save(path).ok()?;
    Some(SaveFileInfo {
        path: path.to_path_buf(),
        name,
        size_bytes,
        modified,
        fingerprint,
        source_hint: source_hint.into(),
    })
}

pub fn discover_fm26_saves(extra_roots: &[PathBuf]) -> Vec<SaveFileInfo> {
    let mut search_roots: Vec<(PathBuf, &'static str)> = Vec::new();
    if let Some(home) = dirs::home_dir() {
        search_roots.push((home.join("Documents/Sports Interactive/Football Manager 26/games"), "Native Documents"));
        search_roots.push((home.join(".local/share/Sports Interactive/Football Manager 26/games"), "XDG Data"));
        search_roots.push((home.join(".wine/drive_c/users"), "Default Wine"));
        search_roots.push((home.join(".local/share/Steam/steamapps/compatdata"), "Steam Proton"));
        search_roots.push((home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam/steamapps/compatdata"), "Flatpak Steam"));
        search_roots.push((home.join("Games"), "Games (Lutris/Heroic)"));
        search_roots.push((home.join(".var/app/com.usebottles.bottles/data/bottles/bottles"), "Bottles"));
    }
    for root in extra_roots {
        search_roots.push((root.clone(), "Custom folder"));
    }

    let mut found = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (root, hint) in search_roots {
        if !root.exists() {
            continue;
        }
        collect_fm_files(&root, hint, 0, 13, &mut seen, &mut found);
    }
    found.sort_by(|a, b| b.modified.cmp(&a.modified));
    found
}

fn collect_fm_files(
    dir: &Path,
    hint: &str,
    depth: usize,
    max_depth: usize,
    seen: &mut std::collections::BTreeSet<PathBuf>,
    out: &mut Vec<SaveFileInfo>,
) {
    if depth > max_depth || out.len() >= 100 {
        return;
    }
    if let Some(name) = dir.file_name().and_then(|n| n.to_str()) {
        if matches!(
            name.to_ascii_lowercase().as_str(),
            "dosdevices" | "windows" | "program files" | "program files (x86)" | "programdata"
        ) {
            return;
        }
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if let Ok(meta) = fs::symlink_metadata(&path) {
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                collect_fm_files(&path, hint, depth + 1, max_depth, seen, out);
            } else if path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("fm"))
                && seen.insert(path.clone())
            {
                if let Some(info) = inspect_save(&path, hint) {
                    out.push(info);
                }
            }
        }
    }
}

pub fn default_backup_dir() -> Option<PathBuf> {
    dirs::data_local_dir().map(|p| p.join("fmeditor/backups"))
}

pub fn auto_guard_dir() -> Option<PathBuf> {
    default_backup_dir().map(|p| p.join("auto-guard"))
}

pub fn backup_save(save: &SaveFileInfo) -> anyhow::Result<PathBuf> {
    let dir = default_backup_dir().ok_or_else(|| anyhow::anyhow!("no user data directory available"))?;
    fs::create_dir_all(&dir)?;
    let stem = save
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("fm26-save");
    let ts = Utc::now().format("%Y%m%d-%H%M%S");
    let dest = dir.join(format!("{stem}-{ts}.fm"));
    fs::copy(&save.path, &dest)?;
    Ok(dest)
}

/// Creates a rolling crash-protection snapshot before enabling Live R/W writes on a save.
/// Skips copying when an identical fingerprint+size snapshot already exists, and retains at most 3 files.
pub fn auto_guard_backup(save: &SaveFileInfo) -> anyhow::Result<Option<PathBuf>> {
    auto_guard_backup_in(save, &auto_guard_dir().ok_or_else(|| anyhow::anyhow!("no user data directory available"))?)
}

fn auto_guard_backup_in(save: &SaveFileInfo, dir: &Path) -> anyhow::Result<Option<PathBuf>> {
    if !save.path.is_file() {
        return Ok(None);
    }
    fs::create_dir_all(dir)?;
    let short_fp: String = save.fingerprint.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(22).collect();
    let marker = format!("-{short_fp}-");

    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.contains(&marker)) {
                if let Ok(meta) = fs::metadata(&p) {
                    if meta.len() == save.size_bytes {
                        return Ok(None);
                    }
                }
            }
        }
    }

    let stem = save
        .path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("fm26-save");
    let ts = Utc::now().format("%Y%m%d-%H%M%S");
    let tmp = dir.join(format!("{stem}{marker}{ts}.fm.tmp"));
    let dest = dir.join(format!("{stem}{marker}{ts}.fm"));
    fs::copy(&save.path, &tmp)?;
    fs::rename(&tmp, &dest)?;

    // Keep at most the newest 3 auto-guard backups so disk usage stays bounded.
    let mut existing: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("fm")))
        .filter_map(|p| fs::metadata(&p).ok()?.modified().ok().map(|m| (m, p)))
        .collect();
    existing.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, old_path) in existing.into_iter().skip(3) {
        let _ = fs::remove_file(old_path);
    }

    Ok(Some(dest))
}

fn is_fm_write_descriptor(target: &str, fdinfo_flags_octal: Option<u32>) -> bool {
    let lower = target.to_ascii_lowercase();
    let in_save_dir = lower.contains("/games/")
        || lower.contains("\\games\\")
        || lower.contains("/temporary/")
        || lower.contains("\\temporary\\");
    let looks_like_save = lower.ends_with(".fm")
        || lower.ends_with(".fm.tmp")
        || lower.ends_with(".fm.bak")
        || (in_save_dir && (lower.contains(".tmp") || lower.contains(".fm")));
    if !looks_like_save {
        return false;
    }
    match fdinfo_flags_octal {
        Some(flags) => (flags & 0o3) != 0,
        None => lower.contains(".tmp") || lower.ends_with(".fm.bak"),
    }
}

/// Checks `/proc/<pid>/fd` in <0.2ms to detect whether FM26 currently has a `.fm` save open for writing.
/// Live freeze writes pause automatically while `true` so memory is never modified mid-serialization.
pub fn is_fm_saving_now(pid: u32) -> bool {
    let fd_dir = PathBuf::from(format!("/proc/{pid}/fd"));
    let Ok(entries) = fs::read_dir(&fd_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let Ok(target) = fs::read_link(entry.path()) else {
            continue;
        };
        let target_str = target.to_string_lossy();
        let flags = entry
            .file_name()
            .to_str()
            .and_then(|fd| fs::read_to_string(format!("/proc/{pid}/fdinfo/{fd}")).ok())
            .and_then(|info| {
                info.lines()
                    .find(|l| l.starts_with("flags:"))
                    .and_then(|l| l.split_whitespace().nth(1))
                    .and_then(|oct| u32::from_str_radix(oct.trim(), 8).ok())
            });
        if is_fm_write_descriptor(&target_str, flags) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprints_and_backs_up_synthetic_save() {
        let dir = std::env::temp_dir().join(format!("fmeditor-save-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let save_path = dir.join("career.fm");
        fs::write(&save_path, b"FM26-SYNTHETIC-SAVE-HEADER").unwrap();
        let saves = discover_fm26_saves(&[dir.clone()]);
        let synthetic = saves.iter().find(|s| s.path == save_path).expect("synthetic save should be discovered");
        assert!(synthetic.fingerprint.starts_with("fm26-"));
        assert_eq!(synthetic.size_bytes, 26);

        let guard_dir = dir.join("guard");
        let first = auto_guard_backup_in(synthetic, &guard_dir).unwrap();
        assert!(first.is_some());
        // Identical fingerprint + size should skip duplicate copy
        let second = auto_guard_backup_in(synthetic, &guard_dir).unwrap();
        assert!(second.is_none());

        assert!(is_fm_write_descriptor("/home/u/games/barca.fm", Some(0o100001)));
        assert!(!is_fm_write_descriptor("/home/u/games/barca.fm", Some(0o100000)));
        assert!(is_fm_write_descriptor("/home/u/games/barca.fm.tmp", None));
        assert!(is_fm_write_descriptor("/home/u/temporary/save123.tmp", Some(0o100002)));
        assert!(is_fm_write_descriptor("/home/u/games/last save overwrite backup.fm", Some(0o100001)));

        let _ = fs::remove_dir_all(&dir);
    }
}
