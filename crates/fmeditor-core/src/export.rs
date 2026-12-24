use crate::{journal::JournalBatch, model::Entity};
use std::{io::Write, path::Path};

pub fn export_json(path: &Path, entities: &[Entity]) -> anyhow::Result<()> {
    let file = std::fs::File::create(path)?;
    serde_json::to_writer_pretty(file, entities)?;
    Ok(())
}

pub fn export_csv(path: &Path, entities: &[Entity]) -> anyhow::Result<()> {
    let mut writer = csv::Writer::from_path(path)?;
    writer.write_record(["id", "kind", "name", "fields_json"])?;
    for entity in entities {
        writer.write_record([
            entity.id.0.to_string(),
            format!("{:?}", entity.kind).to_lowercase(),
            entity.name.clone(),
            serde_json::to_string(&entity.fields)?,
        ])?;
    }
    writer.flush()?;
    Ok(())
}

pub fn export_journal_jsonl(mut output: impl Write, batches: &[JournalBatch]) -> anyhow::Result<()> {
    for batch in batches { serde_json::to_writer(&mut output, batch)?; output.write_all(b"\n")?; }
    Ok(())
}
