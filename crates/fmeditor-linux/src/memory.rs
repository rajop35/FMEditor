use std::{fs::OpenOptions, io, os::unix::fs::FileExt};

#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error("process memory access failed: {0}")]
    Io(#[from] io::Error),
    #[error("short process memory transfer: expected {expected} bytes, got {actual}")]
    Partial { expected: usize, actual: usize },
    #[error("address range overflow")]
    AddressOverflow,
}

pub fn read_memory_into(pid: u32, address: u64, buffer: &mut [u8]) -> Result<(), MemoryError> {
    if address > usize::MAX as u64 { return Err(MemoryError::AddressOverflow); }
    let local = libc::iovec { iov_base: buffer.as_mut_ptr().cast(), iov_len: buffer.len() };
    let remote = libc::iovec { iov_base: address as usize as *mut libc::c_void, iov_len: buffer.len() };
    let transferred = unsafe { libc::process_vm_readv(pid as libc::pid_t, &local, 1, &remote, 1, 0) };
    if transferred == buffer.len() as isize { return Ok(()); }
    read_proc_mem(pid, address, buffer).map_err(|fallback| {
        if transferred >= 0 { MemoryError::Partial { expected: buffer.len(), actual: transferred as usize } } else { MemoryError::Io(fallback) }
    })
}

pub fn read_memory(pid: u32, address: u64, length: usize) -> Result<Vec<u8>, MemoryError> {
    let mut buffer = vec![0u8; length];
    read_memory_into(pid, address, &mut buffer)?;
    Ok(buffer)
}

pub(crate) fn write_memory(pid: u32, address: u64, bytes: &[u8]) -> Result<(), MemoryError> {
    if address > usize::MAX as u64 { return Err(MemoryError::AddressOverflow); }
    let local = libc::iovec { iov_base: bytes.as_ptr() as *mut libc::c_void, iov_len: bytes.len() };
    let remote = libc::iovec { iov_base: address as usize as *mut libc::c_void, iov_len: bytes.len() };
    let transferred = unsafe { libc::process_vm_writev(pid as libc::pid_t, &local, 1, &remote, 1, 0) };
    if transferred == bytes.len() as isize { return Ok(()); }
    if transferred > 0 { return Err(MemoryError::Partial { expected: bytes.len(), actual: transferred as usize }); }
    write_proc_mem(pid, address, bytes).map_err(MemoryError::Io)
}

fn read_proc_mem(pid: u32, address: u64, buffer: &mut [u8]) -> io::Result<()> {
    let file = OpenOptions::new().read(true).open(format!("/proc/{pid}/mem"))?;
    let count = file.read_at(buffer, address)?;
    if count != buffer.len() { return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "short /proc/pid/mem read")); }
    Ok(())
}

fn write_proc_mem(pid: u32, address: u64, bytes: &[u8]) -> io::Result<()> {
    let file = OpenOptions::new().write(true).open(format!("/proc/{pid}/mem"))?;
    let count = file.write_at(bytes, address)?;
    if count != bytes.len() { return Err(io::Error::new(io::ErrorKind::WriteZero, "short /proc/pid/mem write")); }
    Ok(())
}

pub fn read_chunks(pid: u32, address: u64, length: usize, chunk_size: usize) -> Result<Vec<u8>, MemoryError> {
    if chunk_size == 0 { return Err(MemoryError::Io(io::Error::new(io::ErrorKind::InvalidInput, "chunk size must be nonzero"))); }
    let mut output = Vec::with_capacity(length);
    let mut offset = 0usize;
    while offset < length {
        let count = chunk_size.min(length - offset);
        let at = address.checked_add(offset as u64).ok_or(MemoryError::AddressOverflow)?;
        output.extend(read_memory(pid, at, count)?);
        offset += count;
    }
    Ok(output)
}

pub fn read_u32(pid: u32, address: u64) -> Result<u32, MemoryError> {
    let bytes = read_memory(pid, address, 4)?;
    Ok(u32::from_le_bytes(bytes.try_into().expect("fixed size read")))
}

pub fn read_utf8(pid: u32, address: u64, max_length: usize) -> Result<String, MemoryError> {
    let bytes = read_chunks(pid, address, max_length, 256)?;
    let end = bytes.iter().position(|byte| *byte == 0).unwrap_or(bytes.len());
    Ok(String::from_utf8_lossy(&bytes[..end]).into_owned())
}

pub fn read_utf16(pid: u32, address: u64, max_units: usize) -> Result<String, MemoryError> {
    let byte_len = max_units.checked_mul(2).ok_or(MemoryError::AddressOverflow)?;
    let bytes = read_chunks(pid, address, byte_len, 512)?;
    let units: Vec<u16> = bytes.chunks_exact(2).map(|chunk| u16::from_le_bytes([chunk[0], chunk[1]])).take_while(|unit| *unit != 0).collect();
    Ok(String::from_utf16_lossy(&units))
}

pub fn resolve_pointer_chain(pid: u32, base: u64, offsets: &[u64]) -> Result<u64, MemoryError> {
    let Some((last, dereference_offsets)) = offsets.split_last() else { return Ok(base); };
    let mut address = base;
    for offset in dereference_offsets {
        let pointer_bytes = read_memory(pid, address.checked_add(*offset).ok_or(MemoryError::AddressOverflow)?, 8)?;
        address = u64::from_le_bytes(pointer_bytes.try_into().expect("fixed size read"));
    }
    address.checked_add(*last).ok_or(MemoryError::AddressOverflow)
}

pub fn trim_heap() {
    #[cfg(target_os = "linux")]
    unsafe {
        libc::malloc_trim(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_own_process_memory() {
        let value = 0x1234_5678u32;
        let address = (&value as *const u32) as u64;
        assert_eq!(read_u32(std::process::id(), address).unwrap(), value);
    }

    #[test]
    fn writes_only_the_requested_self_process_bytes() {
        let mut value = 0x1234_5678u32;
        let address = (&mut value as *mut u32) as u64;
        write_memory(std::process::id(), address, &0x8765_4321u32.to_le_bytes()).unwrap();
        assert_eq!(value, 0x8765_4321);
    }
}
