use anyhow::{anyhow, bail, Context, Result};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeSection {
    pub name: String,
    pub virtual_address: u32,
    pub virtual_size: u32,
    pub raw_pointer: u32,
    pub raw_size: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pe64Info {
    pub size_of_image: u32,
    pub time_date_stamp: u32,
    pub sections: Vec<PeSection>,
    pub product_version: Option<String>,
}

fn u16_at(data: &[u8], offset: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        data.get(offset..offset + 2)
            .ok_or_else(|| anyhow!("truncated PE header"))?
            .try_into()?,
    ))
}

fn u32_at(data: &[u8], offset: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(offset..offset + 4)
            .ok_or_else(|| anyhow!("truncated PE header"))?
            .try_into()?,
    ))
}

pub fn parse_pe64(data: &[u8]) -> Result<Pe64Info> {
    let mut info = parse_pe64_header(data)?;
    info.product_version = find_fixed_file_version(data);
    Ok(info)
}

/// Fast PE64 parser for huge DLLs (like 500MB `game_plugin.dll`): reads only the header and `.rsrc` section.
pub fn parse_pe64_file(path: &Path) -> Result<Pe64Info> {
    let mut file = File::open(path)?;
    let file_len = file.metadata()?.len();
    let header_len = file_len.min(65_536) as usize;
    let mut header = vec![0u8; header_len];
    let n = file.read(&mut header)?;
    header.truncate(n);

    let mut info = parse_pe64_header(&header)?;

    // Read only the `.rsrc` section (if present) to extract VS_FIXEDFILEINFO version metadata.
    if let Some(rsrc) = info.sections.iter().find(|s| s.name == ".rsrc") {
        let size = usize::try_from(rsrc.raw_size).unwrap_or(0).min(4 * 1024 * 1024);
        if size > 0 && u64::from(rsrc.raw_pointer) < file_len {
            file.seek(SeekFrom::Start(u64::from(rsrc.raw_pointer)))?;
            let max_read = size.min((file_len - u64::from(rsrc.raw_pointer)) as usize);
            let mut rsrc_bytes = vec![0u8; max_read];
            let got = file.read(&mut rsrc_bytes)?;
            rsrc_bytes.truncate(got);
            info.product_version = find_fixed_file_version(&rsrc_bytes);
        }
    }
    Ok(info)
}

fn parse_pe64_header(data: &[u8]) -> Result<Pe64Info> {
    if data.get(..2) != Some(b"MZ") {
        bail!("missing DOS signature");
    }
    let pe_offset = u32_at(data, 0x3c)? as usize;
    if data.get(pe_offset..pe_offset + 4) != Some(b"PE\0\0") {
        bail!("missing PE signature");
    }
    let coff = pe_offset + 4;
    let section_count = usize::from(u16_at(data, coff + 2)?);
    let timestamp = u32_at(data, coff + 4)?;
    let optional_size = usize::from(u16_at(data, coff + 16)?);
    let optional = coff + 20;
    if u16_at(data, optional)? != 0x20b {
        bail!("image is not PE32+");
    }
    let size_of_image = u32_at(data, optional + 56)?;
    let table = optional + optional_size;
    let mut sections = Vec::with_capacity(section_count);
    for i in 0..section_count {
        let at = table + i * 40;
        let header = data.get(at..at + 40).context("truncated section table")?;
        let name_end = header[..8].iter().position(|b| *b == 0).unwrap_or(8);
        let name = String::from_utf8_lossy(&header[..name_end]).into_owned();
        sections.push(PeSection {
            name,
            virtual_size: u32_at(data, at + 8)?,
            virtual_address: u32_at(data, at + 12)?,
            raw_size: u32_at(data, at + 16)?,
            raw_pointer: u32_at(data, at + 20)?,
        });
    }
    Ok(Pe64Info {
        size_of_image,
        time_date_stamp: timestamp,
        sections,
        product_version: None,
    })
}

fn find_fixed_file_version(data: &[u8]) -> Option<String> {
    let needle = 0xfeef04bdu32.to_le_bytes();
    data.windows(4).position(|w| w == needle).and_then(|offset| {
        let ms = u32_at(data, offset + 8).ok()?;
        let ls = u32_at(data, offset + 12).ok()?;
        Some(format!(
            "{}.{}.{}.{}",
            ms >> 16,
            ms & 0xffff,
            ls >> 16,
            ls & 0xffff
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_synthetic_pe64_metadata() {
        let mut data = vec![0u8; 0x200];
        data[..2].copy_from_slice(b"MZ");
        data[0x3c..0x40].copy_from_slice(&0x80u32.to_le_bytes());
        data[0x80..0x84].copy_from_slice(b"PE\0\0");
        data[0x86..0x88].copy_from_slice(&1u16.to_le_bytes());
        data[0x88..0x8c].copy_from_slice(&1234u32.to_le_bytes());
        data[0x94..0x96].copy_from_slice(&0xf0u16.to_le_bytes());
        data[0x98..0x9a].copy_from_slice(&0x20bu16.to_le_bytes());
        data[0xd0..0xd4].copy_from_slice(&0x5000u32.to_le_bytes());
        data[0x188..0x190].copy_from_slice(b".text\0\0\0");
        data[0x190..0x194].copy_from_slice(&0x1000u32.to_le_bytes());
        data[0x194..0x198].copy_from_slice(&0x1000u32.to_le_bytes());
        let info = parse_pe64(&data).unwrap();
        assert_eq!(info.size_of_image, 0x5000);
        assert_eq!(info.sections[0].name, ".text");
        assert_eq!(info.time_date_stamp, 1234);
    }
}
