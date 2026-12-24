use crate::model::{EntityId, FieldPath, FieldValue};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs::{self, File, OpenOptions}, io::{BufRead, BufReader, Write}, path::Path};
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FieldChange {
    pub entity_id: EntityId,
    pub field: FieldPath,
    pub before: FieldValue,
    pub after: FieldValue,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JournalBatch {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub changes: Vec<FieldChange>,
}

impl JournalBatch {
    pub fn new(name: impl Into<String>, changes: Vec<FieldChange>) -> Self {
        Self { id: Uuid::new_v4(), name: name.into(), created_at: Utc::now(), changes }
    }
}

#[derive(Debug, Default)]
pub struct EditJournal {
    batches: Vec<JournalBatch>,
    cursor: usize,
    checkpoints: BTreeMap<String, usize>,
}

impl EditJournal {
    pub fn batches(&self) -> &[JournalBatch] { &self.batches }
    pub fn push(&mut self, batch: JournalBatch) {
        self.batches.truncate(self.cursor);
        self.batches.push(batch);
        self.cursor = self.batches.len();
    }
    pub fn undo_batch(&mut self) -> Option<JournalBatch> {
        if self.cursor == 0 { return None; }
        self.cursor -= 1;
        Some(self.batches[self.cursor].clone())
    }
    pub fn redo_batch(&mut self) -> Option<JournalBatch> {
        if self.cursor >= self.batches.len() { return None; }
        let batch = self.batches[self.cursor].clone();
        self.cursor += 1;
        Some(batch)
    }
    pub fn checkpoint(&mut self, name: impl Into<String>) { self.checkpoints.insert(name.into(), self.cursor); }
    pub fn checkpoints(&self) -> &BTreeMap<String, usize> { &self.checkpoints }
    pub fn rollback_to(&mut self, name: &str) -> Option<Vec<JournalBatch>> {
        let cursor = *self.checkpoints.get(name)?;
        let batches = if cursor < self.cursor { self.batches[cursor..self.cursor].iter().rev().cloned().collect() }
            else { self.batches[self.cursor..cursor.min(self.batches.len())].to_vec() };
        self.cursor = cursor.min(self.batches.len());
        Some(batches)
    }
    pub fn persist_jsonl(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
        let temp = path.with_extension("jsonl.tmp");
        let mut file = File::create(&temp)?;
        for batch in &self.batches { serde_json::to_writer(&mut file, batch)?; file.write_all(b"\n")?; }
        file.sync_all()?;
        fs::rename(temp, path)?;
        Ok(())
    }
    pub fn persist_checkpoints(&self, path: &Path) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
        let temp = path.with_extension("json.tmp");
        fs::write(&temp, serde_json::to_vec_pretty(&self.checkpoints)?)?;
        fs::rename(temp, path)?;
        Ok(())
    }
    pub fn load_checkpoints(&mut self, path: &Path) -> anyhow::Result<()> {
        self.checkpoints = serde_json::from_slice(&fs::read(path)?)?;
        Ok(())
    }
    pub fn load_jsonl(path: &Path) -> anyhow::Result<Self> {
        let file = File::open(path)?;
        let mut journal = Self::default();
        for line in BufReader::new(file).lines() {
            let line = line?;
            if !line.trim().is_empty() { journal.push(serde_json::from_str(&line)?); }
        }
        Ok(journal)
    }
    pub fn append_jsonl(path: &Path, batch: &JournalBatch) -> anyhow::Result<()> {
        if let Some(parent) = path.parent() { fs::create_dir_all(parent)?; }
        let mut file = OpenOptions::new().create(true).append(true).open(path)?;
        serde_json::to_writer(&mut file, batch)?;
        file.write_all(b"\n")?;
        file.sync_all()?;
        Ok(())
    }
}

pub fn default_journal_path() -> Option<std::path::PathBuf> {
    dirs::data_local_dir().map(|p| p.join("fmeditor/journal/edits.jsonl"))
}
