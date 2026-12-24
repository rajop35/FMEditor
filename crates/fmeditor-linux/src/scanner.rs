use anyhow::{bail, Result};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternByte { Exact(u8), Wildcard }

pub fn parse_pattern(input: &str) -> Result<Vec<PatternByte>> {
    input.split_whitespace().map(|token| {
        if token == "??" { Ok(PatternByte::Wildcard) }
        else if token.len() == 2 { u8::from_str_radix(token, 16).map(PatternByte::Exact).map_err(Into::into) }
        else { bail!("invalid pattern token {token:?}") }
    }).collect()
}

pub fn scan_pattern(haystack: &[u8], pattern: &[PatternByte]) -> Vec<usize> {
    if pattern.is_empty() || pattern.len() > haystack.len() { return Vec::new(); }
    haystack.windows(pattern.len()).enumerate().filter_map(|(offset, window)| {
        pattern.iter().zip(window).all(|(expected, actual)| matches!(expected, PatternByte::Wildcard) || *expected == PatternByte::Exact(*actual)).then_some(offset)
    }).collect()
}

pub fn rip_relative_target(instruction_address: u64, instruction_len: u8, displacement: i32) -> Option<u64> {
    let next = instruction_address.checked_add(u64::from(instruction_len))?;
    if displacement >= 0 { next.checked_add(displacement as u64) } else { next.checked_sub(u64::from(displacement.unsigned_abs())) }
}

pub fn verify_invariant<T: PartialEq>(candidate: T, expected: &T) -> bool { &candidate == expected }

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn wildcard_scans_and_resolves_signed_rip_displacement() {
        let pattern = parse_pattern("48 8B ?? 90").unwrap();
        assert_eq!(scan_pattern(&[0x48, 0x8b, 1, 0x90, 0x48, 0x8b, 2, 0x90], &pattern), vec![0, 4]);
        assert_eq!(rip_relative_target(0x1000, 5, -4), Some(0x1001));
    }
}
