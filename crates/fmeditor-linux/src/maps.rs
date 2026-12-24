use std::{fs, io, path::Path};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MapRegion {
    pub start: u64,
    pub end: u64,
    pub permissions: String,
    pub offset: u64,
    pub path: Option<String>,
}

impl MapRegion {
    pub fn readable(&self) -> bool { self.permissions.as_bytes().first() == Some(&b'r') }
    pub fn writable(&self) -> bool { self.permissions.as_bytes().get(1) == Some(&b'w') }
}

pub fn parse_maps(input: &str) -> Vec<MapRegion> {
    input.lines().filter_map(|line| {
        let mut parts = line.split_whitespace();
        let range = parts.next()?;
        let mut bounds = range.splitn(2, '-');
        let start = u64::from_str_radix(bounds.next()?, 16).ok()?;
        let end = u64::from_str_radix(bounds.next()?, 16).ok()?;
        let permissions = parts.next()?.to_owned();
        let offset = u64::from_str_radix(parts.next()?, 16).ok()?;
        let _device = parts.next()?;
        let _inode = parts.next()?;
        let path = parts.next().map(|first| {
            std::iter::once(first).chain(parts).collect::<Vec<_>>().join(" ").trim_end_matches(" (deleted)").to_owned()
        });
        Some(MapRegion { start, end, permissions, offset, path })
    }).collect()
}

pub fn read_process_maps(pid: u32) -> io::Result<Vec<MapRegion>> {
    let path = Path::new("/proc").join(pid.to_string()).join("maps");
    Ok(parse_maps(&fs::read_to_string(path)?))
}

pub fn map_image_range(regions: &[MapRegion], image_base: u64, size_of_image: u32) -> Vec<MapRegion> {
    let image_end = image_base.saturating_add(u64::from(size_of_image));
    regions.iter().filter(|r| r.start < image_end && r.end > image_base).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn maps_parser_keeps_anonymous_ranges_and_image_intersections() {
        let maps = parse_maps("1000-2000 r-xp 00000000 08:01 1 /game/game_plugin.dll\n2000-3000 rw-p 00001000 00:00 0\n");
        assert_eq!(maps.len(), 2);
        assert_eq!(map_image_range(&maps, 0x1800, 0x1000).len(), 2);
    }
}
