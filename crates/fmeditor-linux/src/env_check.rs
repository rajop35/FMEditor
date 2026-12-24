use fmeditor_core::backend::Diagnostic;
use std::{fs, os::unix::fs::MetadataExt};

pub fn diagnostics(target_pid: Option<u32>) -> Vec<Diagnostic> {
    let mut result = Vec::new();
    match fs::read_to_string("/proc/sys/kernel/yama/ptrace_scope") {
        Ok(value) if value.trim() != "0" => result.push(Diagnostic {
            severity: "warning".into(),
            message: format!("kernel.yama.ptrace_scope is {}", value.trim()),
            remediation: Some("Review your system's ptrace policy; FMEditor never changes it automatically.".into()),
        }),
        Err(error) => result.push(Diagnostic { severity: "info".into(), message: format!("Could not read ptrace_scope: {error}"), remediation: None }),
        _ => {}
    }
    if let Some(pid) = target_pid {
        if let (Ok(current), Ok(target)) = (fs::metadata("/proc/self"), fs::metadata(format!("/proc/{pid}"))) {
            if current.uid() != target.uid() {
                result.push(Diagnostic { severity: "error".into(), message: "Target process runs under a different UID.".into(), remediation: Some("Run FMEditor and FM26 in the same user session.".into()) });
            }
        }
    }
    if std::env::var_os("FLATPAK_ID").is_some() || std::path::Path::new("/.flatpak-info").exists() {
        result.push(Diagnostic { severity: "warning".into(), message: "FMEditor appears to be running inside Flatpak.".into(), remediation: Some("Container isolation may prevent access to the Wine/Proton process.".into()) });
    }
    if std::path::Path::new("/run/.containerenv").exists() || std::path::Path::new("/.dockerenv").exists() {
        result.push(Diagnostic { severity: "warning".into(), message: "FMEditor appears to be running in a container.".into(), remediation: Some("Host process and memory visibility may be restricted.".into()) });
    }
    result
}
