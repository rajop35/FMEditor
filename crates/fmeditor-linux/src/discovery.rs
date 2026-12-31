use crate::{
    maps::{map_image_range, read_process_maps, MapRegion},
    pe::{parse_pe64_file, Pe64Info},
};
use fmeditor_core::game::GameVersion;
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launcher {
    SteamProton,
    Heroic,
    Lutris,
    Bottles,
    CustomWine,
    Unknown,
}

impl Launcher {
    pub fn label(&self) -> &'static str {
        match self {
            Self::SteamProton => "STEAM / PROTON",
            Self::Heroic => "HEROIC",
            Self::Lutris => "LUTRIS",
            Self::Bottles => "BOTTLES",
            Self::CustomWine => "WINE",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProcessCandidate {
    pub pid: u32,
    pub game_version: Option<GameVersion>,
    pub executable: PathBuf,
    pub command_line: String,
    pub launcher: Launcher,
    pub wine_prefix: Option<PathBuf>,
    pub plugin_path: Option<PathBuf>,
    pub plugin_info: Option<Pe64Info>,
    pub module_base: Option<u64>,
    pub image_regions: Vec<MapRegion>,
}

pub fn classify_launcher(path: &str, prefix: Option<&str>) -> Launcher {
    let value = format!(
        "{} {}",
        path.to_ascii_lowercase(),
        prefix.unwrap_or_default().to_ascii_lowercase()
    );
    if value.contains("steamapps/compatdata") || value.contains("steam/steamapps") {
        Launcher::SteamProton
    } else if value.contains("heroic") {
        Launcher::Heroic
    } else if value.contains("lutris") {
        Launcher::Lutris
    } else if value.contains("bottles") {
        Launcher::Bottles
    } else if prefix.is_some() {
        Launcher::CustomWine
    } else {
        Launcher::Unknown
    }
}

/// Checks whether a process's host executable basename and `argv[0]` correspond to the real `fm.exe`
/// (filtering out launcher wrappers like `python3`, `srt-bwrap`, `pv-adverb`, and `umu.exe`).
pub fn is_fm_game_process(exe_basename: &str, raw_cmdline: &[u8]) -> bool {
    let exe_lower = exe_basename.to_ascii_lowercase();
    let valid_host_exe = matches!(
        exe_lower.as_str(),
        "fm.exe" | "wine-preloader" | "wine64-preloader" | "wine" | "wine64"
    );
    if !valid_host_exe {
        return false;
    }
    if exe_lower == "fm.exe" {
        return true;
    }
    // Extract argv[0] (Wine sets argv[0] to e.g. `X:\MyGames\Football Manager 26\fm.exe`).
    let first_arg = raw_cmdline
        .split(|b| *b == 0)
        .find(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).trim().to_owned())
        .unwrap_or_default();
    // Wine sometimes pads argv[0] with spaces or wraps it in quotes.
    let cleaned = first_arg.trim().trim_matches('"');
    let arg_basename = cleaned
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    arg_basename == "fm.exe"
}

pub fn scan_processes() -> Vec<ProcessCandidate> {
    let Ok(entries) = fs::read_dir("/proc") else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter_map(|entry| {
            let pid = entry.file_name().to_string_lossy().parse::<u32>().ok()?;
            let root = entry.path();
            let cmd = fs::read(root.join("cmdline")).ok()?;
            let exe = fs::read_link(root.join("exe")).ok()?;
            let basename = exe.file_name()?.to_string_lossy();
            if !is_fm_game_process(&basename, &cmd) {
                return None;
            }
            let command_line = String::from_utf8_lossy(&cmd).replace('\0', " ").trim().to_owned();
            let maps = read_process_maps(pid).ok()?;
            let is_game_plugin = |p: &str| {
                let lower = p.to_ascii_lowercase();
                lower.ends_with("/fm_data/plugins/x86_64/game_plugin.dll")
                    || lower.ends_with("/game_plugin.dll")
            };
            let is_fm_exe = |p: &str| {
                let lower = p.to_ascii_lowercase();
                lower.ends_with("/fm.exe") || lower.ends_with("\\fm.exe")
            };
            let gp_path = maps
                .iter()
                .filter_map(|m| m.path.as_ref())
                .find(|p| is_game_plugin(p))
                .map(PathBuf::from);
            let game_version = if let Some(ref gp) = gp_path {
                GameVersion::from_hint(&gp.to_string_lossy())
                    .or_else(|| GameVersion::from_hint(&command_line))
                    .or(Some(GameVersion::Fm26))
            } else {
                match GameVersion::from_hint(&command_line) {
                    Some(GameVersion::Fm24) => Some(GameVersion::Fm24),
                    other => other,
                }
            };
            let use_exe_module = gp_path.is_none() && game_version == Some(GameVersion::Fm24);
            let plugin_path = if use_exe_module {
                maps.iter()
                    .filter_map(|m| m.path.as_ref())
                    .find(|p| is_fm_exe(p))
                    .map(PathBuf::from)
            } else {
                gp_path
            };
            let plugin_info = plugin_path
                .as_ref()
                .and_then(|path| parse_pe64_file(path).ok());
            let module_base = maps
                .iter()
                .filter(|region| {
                    region.path.as_ref().is_some_and(|p| {
                        if use_exe_module {
                            is_fm_exe(p)
                        } else {
                            is_game_plugin(p)
                        }
                    })
                })
                .map(|region| region.start.saturating_sub(region.offset))
                .min();
            let image_regions = match (module_base, plugin_info.as_ref()) {
                (Some(base), Some(info)) => map_image_range(&maps, base, info.size_of_image),
                _ => Vec::new(),
            };
            let prefix = infer_process_prefix(pid).or_else(|| infer_prefix(&command_line));
            let launcher = classify_launcher(
                &command_line,
                prefix.as_ref().map(|p| p.to_string_lossy()).as_deref(),
            );
            Some(ProcessCandidate {
                pid,
                game_version,
                launcher,
                executable: exe,
                command_line,
                wine_prefix: prefix,
                plugin_path,
                plugin_info,
                module_base,
                image_regions,
            })
        })
        .collect()
}

/// ASCII-safe prefix extraction that keeps the full prefix directory (e.g. `.../compatdata/<appid>/pfx`).
pub fn infer_prefix(command: &str) -> Option<PathBuf> {
    let lower = command.to_ascii_lowercase();
    if let Some(pos) = lower.find("/steamapps/compatdata/") {
        let after = pos + "/steamapps/compatdata/".len();
        let rest = &command[after..];
        let appid_end = rest.find(['/', ' ']).unwrap_or(rest.len());
        if appid_end > 0 {
            let mut prefix = PathBuf::from(&command[..after + appid_end]);
            prefix.push("pfx");
            return Some(prefix);
        }
    }
    if let Some(pos) = lower.find("/bottles/bottles/") {
        let after = pos + "/bottles/bottles/".len();
        let rest = &command[after..];
        let name_end = rest.find(['/', ' ']).unwrap_or(rest.len());
        if name_end > 0 {
            return Some(PathBuf::from(&command[..after + name_end]));
        }
    }
    for marker in ["/heroic/", "/lutris/"] {
        if let Some(pos) = lower.find(marker) {
            let after = pos + marker.len();
            let rest = &command[after..];
            let seg_end = rest.find(['/', ' ']).unwrap_or(rest.len());
            if seg_end > 0 {
                return Some(PathBuf::from(&command[..after + seg_end]));
            }
        }
    }
    None
}

fn infer_process_prefix(pid: u32) -> Option<PathBuf> {
    let data = fs::read(format!("/proc/{pid}/environ")).ok()?;
    let mut compat_data = None;
    let mut wine_prefix = None;
    for entry in data.split(|byte| *byte == 0).filter_map(|e| std::str::from_utf8(e).ok()) {
        if let Some(v) = entry.strip_prefix("WINEPREFIX=") {
            let trimmed = v.trim_end_matches('/');
            if !trimmed.is_empty() {
                wine_prefix = Some(PathBuf::from(trimmed));
            }
        } else if let Some(v) = entry.strip_prefix("STEAM_COMPAT_DATA_PATH=") {
            let trimmed = v.trim_end_matches('/');
            if !trimmed.is_empty() {
                compat_data = Some(Path::new(trimmed).join("pfx"));
            }
        }
    }
    wine_prefix.or(compat_data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_common_wine_prefixes() {
        assert_eq!(
            classify_launcher("/home/user/.steam/steamapps/compatdata/1/pfx", None),
            Launcher::SteamProton
        );
        assert_eq!(
            classify_launcher("/home/user/.local/share/bottles/bottles/fm", None),
            Launcher::Bottles
        );
        assert_eq!(
            classify_launcher("/home/user/Games/Heroic/Prefixes/FM26", None),
            Launcher::Heroic
        );
        assert_eq!(
            classify_launcher("fm.exe", Some("/home/user/.wine-fm")),
            Launcher::CustomWine
        );
    }

    #[test]
    fn filters_out_heroic_proton_and_umu_wrappers() {
        assert!(!is_fm_game_process("python3.14", b"/usr/bin/umu-run\0/game/fm.exe\0"));
        assert!(!is_fm_game_process("srt-bwrap", b"srt-bwrap\0--args\0/game/fm.exe\0"));
        assert!(!is_fm_game_process("pv-adverb", b"pv-adverb\0/game/fm.exe\0"));
        assert!(!is_fm_game_process(
            "wine-preloader",
            b"c:\\windows\\system32\\umu.exe\0/home/user/fm.exe\0"
        ));
        assert!(is_fm_game_process(
            "wine-preloader",
            b"X:\\MyGames\\Football Manager 26\\fm.exe\0\0"
        ));
        assert!(is_fm_game_process(
            "wine64-preloader",
            b"\"Z:\\Games\\FM26\\FM.EXE\"\0"
        ));
    }

    #[test]
    fn infer_prefix_keeps_full_prefix_and_handles_unicode() {
        assert_eq!(
            infer_prefix("/home/café/.steam/steamapps/compatdata/2252570/pfx/drive_c/fm.exe"),
            Some(PathBuf::from("/home/café/.steam/steamapps/compatdata/2252570/pfx"))
        );
        assert_eq!(
            infer_prefix("/home/user/.var/app/com.usebottles.bottles/data/bottles/bottles/FM26/drive_c/fm.exe"),
            Some(PathBuf::from("/home/user/.var/app/com.usebottles.bottles/data/bottles/bottles/FM26"))
        );
        assert_eq!(
            infer_prefix("/home/user/Games/Heroic/FM26/fm.exe"),
            Some(PathBuf::from("/home/user/Games/Heroic/FM26"))
        );
        assert_eq!(infer_prefix("İ/some/path/fm.exe"), None);
    }
}
