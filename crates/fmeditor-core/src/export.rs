use crate::{journal::JournalBatch, model::Entity};
use std::{collections::BTreeSet, io::Write, path::Path};

pub fn export_json(path: &Path, entities: &[Entity]) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(path)?;
    serde_json::to_writer_pretty(file, entities)?;
    Ok(())
}

pub fn export_csv(path: &Path, entities: &[Entity]) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut keys = BTreeSet::new();
    for entity in entities {
        for key in entity.fields.keys() {
            keys.insert(key.0.clone());
        }
    }
    let ordered_keys: Vec<String> = keys.into_iter().map(|k| k.into_owned()).collect();

    let mut writer = csv::Writer::from_path(path)?;
    let mut header = vec!["id".to_owned(), "kind".to_owned(), "name".to_owned()];
    header.extend(ordered_keys.iter().cloned());
    writer.write_record(&header)?;

    for entity in entities {
        let mut row = vec![
            entity.id.0.to_string(),
            format!("{:?}", entity.kind).to_lowercase(),
            entity.name.clone(),
        ];
        for key in &ordered_keys {
            let value = entity
                .field(key)
                .map(|v| v.format_short())
                .unwrap_or_default();
            row.push(value);
        }
        writer.write_record(&row)?;
    }
    writer.flush()?;
    Ok(())
}

pub fn export_journal_jsonl(mut output: impl Write, batches: &[JournalBatch]) -> anyhow::Result<()> {
    for batch in batches {
        serde_json::to_writer(&mut output, batch)?;
        output.write_all(b"\n")?;
    }
    Ok(())
}
