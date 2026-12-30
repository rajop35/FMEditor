use chrono::Local;
use std::{
    collections::VecDeque,
    fmt::Write as _,
    sync::{Arc, Mutex},
};

const MAX_LOG_ENTRIES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagLevel {
    Ok,
    Info,
    Warn,
    Error,
}

impl DiagLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ok => "OK",
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ISSUE",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagEntry {
    pub seq: u64,
    pub timestamp: String,
    pub level: DiagLevel,
    pub area: String,
    pub summary: String,
    pub advice: Option<String>,
}

#[derive(Debug, Default)]
struct Inner {
    next_seq: u64,
    entries: VecDeque<DiagEntry>,
}

/// Thread-safe bounded diagnostic log shared between core, live memory workers, and the GTK UI.
#[derive(Debug, Clone, Default)]
pub struct DiagLog {
    inner: Arc<Mutex<Inner>>,
}

impl DiagLog {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(
        &self,
        level: DiagLevel,
        area: impl Into<String>,
        summary: impl Into<String>,
        advice: Option<String>,
    ) -> u64 {
        let timestamp = Local::now().format("%H:%M:%S").to_string();
        let Ok(mut guard) = self.inner.lock() else {
            return 0;
        };
        guard.next_seq += 1;
        let seq = guard.next_seq;
        if guard.entries.len() >= MAX_LOG_ENTRIES {
            guard.entries.pop_front();
        }
        guard.entries.push_back(DiagEntry {
            seq,
            timestamp,
            level,
            area: area.into(),
            summary: summary.into(),
            advice,
        });
        seq
    }

    pub fn ok(&self, area: impl Into<String>, summary: impl Into<String>) {
        self.push(DiagLevel::Ok, area, summary, None);
    }

    pub fn info(&self, area: impl Into<String>, summary: impl Into<String>) {
        self.push(DiagLevel::Info, area, summary, None);
    }

    pub fn warn(
        &self,
        area: impl Into<String>,
        summary: impl Into<String>,
        advice: impl Into<String>,
    ) {
        self.push(DiagLevel::Warn, area, summary, Some(advice.into()));
    }

    pub fn error(
        &self,
        area: impl Into<String>,
        summary: impl Into<String>,
        advice: impl Into<String>,
    ) {
        self.push(DiagLevel::Error, area, summary, Some(advice.into()));
    }

    pub fn snapshot(&self) -> (u64, Vec<DiagEntry>) {
        let Ok(guard) = self.inner.lock() else {
            return (0, Vec::new());
        };
        (guard.next_seq, guard.entries.iter().cloned().collect())
    }

    pub fn seq(&self) -> u64 {
        self.inner.lock().map(|g| g.next_seq).unwrap_or(0)
    }

    pub fn counts(&self) -> (usize, usize, usize) {
        let Ok(guard) = self.inner.lock() else {
            return (0, 0, 0);
        };
        let mut warns = 0usize;
        let mut errors = 0usize;
        for e in &guard.entries {
            match e.level {
                DiagLevel::Warn => warns += 1,
                DiagLevel::Error => errors += 1,
                DiagLevel::Ok | DiagLevel::Info => {}
            }
        }
        (guard.entries.len(), warns, errors)
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.entries.clear();
            guard.next_seq += 1;
        }
    }

    pub fn format_plain(&self) -> String {
        let (_, entries) = self.snapshot();
        let mut out = String::new();
        for e in &entries {
            let _ = writeln!(out, "[{}] [{}] {}: {}", e.timestamp, e.level.label(), e.area, e.summary);
            if let Some(tip) = &e.advice {
                let _ = writeln!(out, "    -> Tip: {tip}");
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diag_log_caps_entries_and_formats_advice() {
        let log = DiagLog::new();
        for i in 0..(MAX_LOG_ENTRIES + 25) {
            log.info("Test", format!("msg {i}"));
        }
        let (_, entries) = log.snapshot();
        assert_eq!(entries.len(), MAX_LOG_ENTRIES);
        assert_eq!(entries[0].summary, "msg 25");

        log.error("Save Guard", "Blocked stale write", "Re-attach to refresh game pointers.");
        let (_, warns, errors) = log.counts();
        assert_eq!(warns, 0);
        assert_eq!(errors, 1);
        assert!(log.format_plain().contains("Tip: Re-attach to refresh game pointers."));
    }
}
