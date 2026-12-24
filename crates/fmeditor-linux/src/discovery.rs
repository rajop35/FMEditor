use crate::{maps::{map_image_range, read_process_maps, MapRegion}, pe::{parse_pe64, Pe64Info}};
use std::{fs, path::{Path, PathBuf}};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Launcher { SteamProton, Heroic, Lutris, Bottles, CustomWine, Unknown }

#[derive(Debug, Clone)]
pub struct ProcessCandidate {
    pub pid: u32,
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
    let value = format!("{} {}", path.to_lowercase(), prefix.unwrap_or_default().to_lowercase());
    if value.contains("steamapps/compatdata") || value.contains("steam/steamapps") { Launcher::SteamProton }
    else if value.contains("heroic") { Launcher::Heroic }
    else if value.contains("lutris") { Launcher::Lutris }
    else if value.contains("bottles") { Launcher::Bottles }
    else if prefix.is_some() { Launcher::CustomWine }
    else { Launcher::Unknown }
}

pub fn scan_processes() -> Vec<ProcessCandidate> {
    let Ok(entries) = fs::read_dir("/proc") else { return Vec::new(); };
    entries.filter_map(Result::ok).filter_map(|entry| {
        let pid = entry.file_name().to_string_lossy().parse::<u32>().ok()?;
        let root = entry.path();
        let cmd = fs::read(root.join("cmdline")).ok()?;
        let command_line = String::from_utf8_lossy(&cmd).replace('\0', " ").trim().to_owned();
        let exe = fs::read_link(root.join("exe")).ok()?;
        let basename = exe.file_name()?.to_string_lossy().to_lowercase();
        if basename != "fm.exe" && !command_line.to_lowercase().contains("fm.exe") { return None; }
        if ["wineserver", "explorer.exe", "services.exe", "conhost.exe"].iter().any(|name| basename.contains(name)) { return None; }
        let maps = read_process_maps(pid).ok()?;
        let plugin_path = maps.iter().filter_map(|m| m.path.as_ref()).find(|p| p.ends_with("/fm_Data/Plugins/x86_64/game_plugin.dll") || p.ends_with("/game_plugin.dll")).map(PathBuf::from);
        let plugin_info = plugin_path.as_ref().and_then(|path| fs::read(path).ok()).and_then(|data| parse_pe64(&data).ok());
        let module_base = maps.iter().find(|region| region.path.as_ref().is_some_and(|p| p.ends_with("/game_plugin.dll"))).map(|region| region.start.saturating_sub(region.offset));
        let image_regions = match (module_base, plugin_info.as_ref()) {
            (Some(base), Some(info)) => map_image_range(&maps, base, info.size_of_image),
            _ => Vec::new(),
        };
        let prefix = infer_process_prefix(pid).or_else(|| infer_prefix(&command_line));
        Some(ProcessCandidate { pid, launcher: classify_launcher(&command_line, prefix.as_ref().map(|p| p.to_string_lossy()).as_deref()), executable: exe, command_line, wine_prefix: prefix, plugin_path, plugin_info, module_base, image_regions })
    }).collect()
}

fn infer_prefix(command: &str) -> Option<PathBuf> {
    let lower = command.to_lowercase();
    for marker in ["/steamapps/compatdata/", "/heroic/", "/lutris/", "/bottles/"] {
        if let Some(index) = lower.find(marker) {
            let prefix_start = if marker.contains("steamapps") { index } else { index };
            return Some(Path::new(&command[..prefix_start]).to_path_buf());
        }
    }
    None
}

fn infer_process_prefix(pid: u32) -> Option<PathBuf> {
    let data = fs::read(format!("/proc/{pid}/environ")).ok()?;
    data.split(|byte| *byte == 0).filter_map(|entry| std::str::from_utf8(entry).ok())
        .find_map(|entry| entry.strip_prefix("WINEPREFIX=").map(PathBuf::from))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn classifies_common_wine_prefixes() {
        assert_eq!(classify_launcher("/home/user/.steam/steamapps/compatdata/1/pfx", None), Launcher::SteamProton);
        assert_eq!(classify_launcher("/home/user/.local/share/bottles/bottles/fm", None), Launcher::Bottles);
    }
}
