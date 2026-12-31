//! Live Football Manager 26 (`game_plugin.dll`) memory backend for Linux (Wine/Proton).
//!
//! Field offsets, `.sdata` / entity-array RVAs, and encoding formulas for the FM26
//! 2026-10 patch build are derived from `barak14/fm-editor` (GPL-3.0-or-later):
//!   https://github.com/barak14/fm-editor
//!   - `docs/fm26/memory-layout.md`
//!   - `src/fields/fm26/{mod,player,staff,club}.rs`
//!
//! Writes always perform pre-write byte verification via `process_vm_readv` and roll
//! back prior writes in the batch if a subsequent write fails.

use crate::{
    discovery::ProcessCandidate,
    memory::{read_memory, read_memory_into, write_memory},
    saves::is_fm_saving_now,
    schemas::{schema_for, FieldEncoding, GameSchema},
};
use fmeditor_core::{
    backend::{AttachmentInfo, BackendError, BackendMode, Diagnostic, GameBackend},
    diag_log::DiagLog,
    freeze::FreezeRule,
    game::{GameVersion, VerificationTier},
    model::{Entity, EntityId, EntityKind, FieldPath, FieldValue},
};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, RwLock,
    },
};

// Re-export FM26 26.3.2 constants for backwards compatibility; runtime uses `self.schema`.
pub const RVA_PLAYERS_DATA: u64 = 0x4E4_9678;
pub const RVA_PLAYERS_END: u64 = 0x4E4_9680;
pub const RVA_STAFF_DATA: u64 = 0x4E4_96C0;
pub const RVA_STAFF_END: u64 = 0x4E4_96C8;
pub const RVA_CLUBS_DATA: u64 = 0x4E4_9830;
pub const RVA_CLUBS_END: u64 = 0x4E4_9838;

const PLAYER_STRUCT_SIZE: usize = 0x440;
const STAFF_STRUCT_SIZE: usize = 0x268; // Max across FM24 (0x268), FM26 (0x240), FM27 (0x240)
const SAVE_COOLDOWN_MS: u64 = 4_000;

pub type LiveFmBackend = Fm26LiveBackend;

fn monotonic_ms() -> u64 {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    START.get_or_init(std::time::Instant::now).elapsed().as_millis() as u64
}

fn is_valid_player_person_off(off: usize) -> bool {
    (0x280..=0x3D0).contains(&off) && off + 0x64 <= PLAYER_STRUCT_SIZE
}

fn read_player_person_off_with_cache(
    pid: u32,
    ptr: u64,
    vbptr_cache: &mut HashMap<u64, usize>,
) -> Option<usize> {
    let vbptr = read_u64(pid, ptr + 0x08).filter(|&p| valid_ptr(p))?;
    if let Some(&cached) = vbptr_cache.get(&vbptr) {
        return Some(cached);
    }
    let bytes = read_memory(pid, vbptr + 0x08, 4).ok()?;
    let delta = i32::from_le_bytes(bytes.try_into().ok()?);
    let off = usize::try_from(delta.checked_add(0x08)?).ok()?;
    if is_valid_player_person_off(off) {
        vbptr_cache.insert(vbptr, off);
        Some(off)
    } else {
        None
    }
}

fn read_player_person_off(pid: u32, ptr: u64) -> Option<usize> {
    let vbptr = read_u64(pid, ptr + 0x08).filter(|&p| valid_ptr(p))?;
    let bytes = read_memory(pid, vbptr + 0x08, 4).ok()?;
    let delta = i32::from_le_bytes(bytes.try_into().ok()?);
    let off = usize::try_from(delta.checked_add(0x08)?).ok()?;
    is_valid_player_person_off(off).then_some(off)
}

fn looks_like_ptr_u64(v: u64) -> bool {
    valid_ptr(v)
}

/// Detects a live 64-bit Windows/Wine DLL/module/stack pointer stored at `buf[off..off+8]`.
/// Specifically guards against misinterpreting the high 32 bits (`0x0000_6FFF` = `28671`)
/// of a `game_plugin.dll` vtable/module pointer as a small positive `i32` club budget,
/// without falsely rejecting real clubs that have small wage budgets (`1..=32767`) or negative balances.
fn looks_like_64bit_ptr_at(buf: &[u8], off: usize) -> bool {
    if buf.len() < off + 8 {
        return false;
    }
    let lo = slice_u32(buf, off);
    let hi = slice_u32(buf, off + 4);
    let q = u64::from(lo) | (u64::from(hi) << 32);
    if !valid_ptr(q) || lo == 0 {
        return false;
    }
    // Wine/Proton 64-bit DLL/module & stack pointers sit in `0x6000..=0x7FFF` high dword
    // (including `0x6FFF` = `28671`, observed on reserve/B clubs right before crashes).
    (0x6000..=0x7FFF).contains(&hi)
}

fn is_valid_club_bgt_buf(bbuf: &[u8], uid: u32) -> bool {
    if bbuf.len() < 0x14 {
        return false;
    }
    // Never treat a struct whose first two qwords contain live 64-bit pointers as a budget block.
    // On lower-tier/B/reserve clubs, `bgt_ptr + 0x04` was observed holding `28671` (`0x0000_6FFF`),
    // the upper dword of a live DLL pointer; overwriting it crashes FM26 on Continue.
    if looks_like_64bit_ptr_at(bbuf, 0x00) || looks_like_64bit_ptr_at(bbuf, 0x08) {
        return false;
    }
    let tb = slice_i32(bbuf, 0x04);
    let tr = slice_i32(bbuf, 0x08);
    let wb = slice_i32(bbuf, 0x0C);
    // Allow negative transfer budgets/remaining (clubs in debt / negative balance) and large wage budgets,
    // while rejecting non-budget sentinel structs (observed `wb == uid + 1` or pointer fragments like `0x6FFF`).
    (-2_000_000_000..=2_000_000_000).contains(&tb)
        && (-2_000_000_000..=2_000_000_000).contains(&tr)
        && (0..=500_000_000).contains(&wb)
        && wb as u32 != uid.saturating_add(1)
}

fn is_valid_club_fin_buf(fbuf: &[u8]) -> bool {
    if fbuf.len() < 0x18 {
        return false;
    }
    !looks_like_64bit_ptr_at(fbuf, 0x10) && !looks_like_64bit_ptr_at(fbuf, 0x14)
}

const TAG_PLAYER: u32 = 0x1000_0000;
const TAG_STAFF: u32 = 0x2000_0000;
const TAG_CLUB: u32 = 0x3000_0000;

/// Returns `true` only when writes are requested AND permitted by the schema's verification tier
/// (or explicitly opted into for `Experimental` schemas). `Unverified` schemas never allow writes.
fn effective_read_write(requested_rw: bool, tier: VerificationTier, allow_experimental: bool) -> bool {
    if !requested_rw {
        return false;
    }
    match tier {
        VerificationTier::Verified => true,
        VerificationTier::Experimental => allow_experimental,
        VerificationTier::Unverified => false,
    }
}

/// Compact per-entity live memory pointers (replaces `BTreeMap<FieldPath, LiveAddr>` to save ~600+ MB RAM).
/// Every write re-verifies the entity's live UID and sub-base offsets so stale/freed structs
/// can never be corrupted when FM26 saves or reloads.
#[derive(Debug, Clone, Copy)]
enum LiveEntityPtrs {
    Player {
        uid: u32,
        ptr: u64,
        person_off: usize,
    },
    Staff {
        uid: u32,
        ptr: u64,
    },
    Club {
        uid: u32,
        ptr: u64,
        info_ptr: u64,
        fin_ptr: u64,
        bgt_ptr: u64,
        stadium_ptr: u64,
    },
}

const STAFF_ROLE_NAMES: &[(usize, &str, &str)] = &[
    (0, "roles.manager", "Manager"),
    (1, "roles.assistant_manager", "Asst Manager"),
    (2, "roles.coach", "Coach"),
    (3, "roles.medical", "Physio"),
    (4, "roles.scout", "Scout"),
    (5, "roles.gk_coach", "GK Coach"),
    (6, "roles.fitness_coach", "Fitness Coach"),
    (7, "roles.set_piece_coach", "Set Piece Coach"),
    (9, "roles.dof", "Director of Football"),
    (10, "roles.head_of_youth", "Head of Youth Dev"),
    (11, "roles.loan_manager", "Loan Manager"),
    (12, "roles.data_analyst", "Data Analyst"),
    (13, "roles.sports_scientist", "Sports Scientist"),
    (14, "roles.technical_director", "Technical Director"),
];

impl LiveEntityPtrs {
    fn uid(self) -> u32 {
        match self {
            Self::Player { uid, .. } | Self::Staff { uid, .. } | Self::Club { uid, .. } => uid,
        }
    }

    /// Re-verifies the entity header UID in live game memory and refreshes sub-record pointers
    /// before any write occurs, preventing writes into freed or reallocated C++ structs.
    fn verify_and_refresh(self, pid: u32, schema: &GameSchema) -> Result<Self, String> {
        match self {
            Self::Player { uid, ptr, person_off } => {
                if !valid_ptr(ptr) {
                    return Err("invalid player pointer".into());
                }
                let live_uid = read_u32(pid, ptr + schema.player_uid_off as u64)
                    .ok_or_else(|| "could not read live player UID".to_owned())?;
                if live_uid != uid {
                    return Err(format!("player UID mismatch in memory (expected {uid}, got {live_uid})"));
                }
                let ca = read_memory(pid, ptr + schema.player_ca_off as u64, 2)
                    .ok()
                    .and_then(|b| b.try_into().ok().map(u16::from_le_bytes))
                    .unwrap_or(999);
                let pa = read_memory(pid, ptr + schema.player_pa_off as u64, 2)
                    .ok()
                    .and_then(|b| b.try_into().ok().map(u16::from_le_bytes))
                    .unwrap_or(999);
                if ca > 200 || pa > 200 {
                    return Err("player CA/PA header out of range (struct moved or freed)".into());
                }
                if schema.player_uses_vbptr {
                    let live_person_off = read_player_person_off(pid, ptr).unwrap_or(person_off);
                    if !is_valid_player_person_off(live_person_off) {
                        return Err("player Person base offset invalid in memory".into());
                    }
                    // Guard: verify `person_base + 0x48` is NOT a pointer before allowing hidden attr writes.
                    if let Some(hidden_q) = read_u64(pid, ptr + live_person_off as u64 + 0x48) {
                        if looks_like_ptr_u64(hidden_q) {
                            return Err("player Person hidden block points to heap address (layout mismatch)".into());
                        }
                    }
                    Ok(Self::Player {
                        uid,
                        ptr,
                        person_off: live_person_off,
                    })
                } else {
                    Ok(Self::Player {
                        uid,
                        ptr,
                        person_off: 0,
                    })
                }
            }
            Self::Staff { uid, ptr } => {
                if !valid_ptr(ptr) {
                    return Err("invalid staff pointer".into());
                }
                let live_uid = read_u32(pid, ptr + schema.staff_uid_off as u64)
                    .ok_or_else(|| "could not read live staff UID".to_owned())?;
                if live_uid != uid {
                    return Err(format!("staff UID mismatch in memory (expected {uid}, got {live_uid})"));
                }
                Ok(Self::Staff { uid, ptr })
            }
            Self::Club { uid, ptr, stadium_ptr, .. } => {
                if !valid_ptr(ptr) {
                    return Err("invalid club pointer".into());
                }
                let live_uid = read_u32(pid, ptr + 0x0C)
                    .ok_or_else(|| "could not read live club UID".to_owned())?;
                if live_uid != uid {
                    return Err(format!("club UID mismatch in memory (expected {uid}, got {live_uid})"));
                }
                let live_info = read_u64(pid, ptr + 0x100).filter(|&p| valid_ptr(p)).unwrap_or(0);
                let live_fin_raw = read_u64(pid, ptr + 0x150).filter(|&p| valid_ptr(p)).unwrap_or(0);
                let mut live_fin = 0u64;
                let mut live_bgt = 0u64;
                if valid_ptr(live_fin_raw) {
                    if let Ok(fbuf) = read_memory(pid, live_fin_raw, 0x50) {
                        let bptr = slice_u64(&fbuf, 0x48);
                        let mut bgt_suspicious = false;
                        if valid_ptr(bptr) {
                            if let Ok(bbuf) = read_memory(pid, bptr, 0x14) {
                                if is_valid_club_bgt_buf(&bbuf, uid) {
                                    live_bgt = bptr;
                                } else if looks_like_64bit_ptr_at(&bbuf, 0x00) || looks_like_64bit_ptr_at(&bbuf, 0x08) {
                                    bgt_suspicious = true;
                                }
                            }
                        }
                        if is_valid_club_fin_buf(&fbuf) {
                            let bal = slice_i32(&fbuf, 0x14);
                            if !(bgt_suspicious && (0..=10).contains(&bal)) {
                                live_fin = live_fin_raw;
                            }
                        }
                    }
                }
                let live_stadium = read_u64(pid, ptr + 0x18)
                    .filter(|&p| valid_ptr(p))
                    .and_then(|tv| read_u64(pid, tv).filter(|&p| valid_ptr(p)))
                    .and_then(|st| read_u64(pid, st + 0x78).filter(|&p| valid_ptr(p)))
                    .unwrap_or(stadium_ptr);
                Ok(Self::Club {
                    uid,
                    ptr,
                    info_ptr: live_info,
                    fin_ptr: live_fin,
                    bgt_ptr: live_bgt,
                    stadium_ptr: live_stadium,
                })
            }
        }
    }

    fn resolve(self, field: &str, schema: &GameSchema) -> Option<LiveAddr> {
        match self {
            Self::Player { ptr, person_off, .. } => {
                if schema.player_uses_vbptr {
                    if is_valid_player_person_off(person_off) {
                        let pbase = ptr + person_off as u64;
                        if let Some(&(_, rel)) = schema.player_person_hidden_offsets.iter().find(|&&(k, _)| k == field) {
                            return Some(LiveAddr {
                                address: pbase + rel as u64,
                                encoding: FieldEncoding::DirectU8 { max: 20 },
                            });
                        }
                        match field {
                            "dob.day" => {
                                return Some(LiveAddr {
                                    address: pbase + 0x60,
                                    encoding: FieldEncoding::U16 { max: 366 },
                                });
                            }
                            "dob.year" => {
                                return Some(LiveAddr {
                                    address: pbase + 0x62,
                                    encoding: FieldEncoding::U16 { max: schema.age_reference_year.saturating_sub(11) },
                                });
                            }
                            "age" => {
                                return Some(LiveAddr {
                                    address: pbase + 0x62,
                                    encoding: FieldEncoding::AgeFromDobYear,
                                });
                            }
                            _ => {}
                        }
                    }
                } else {
                    if let Some(&(_, off)) = schema.player_person_hidden_offsets.iter().find(|&&(k, _)| k == field) {
                        return Some(LiveAddr {
                            address: ptr + off as u64,
                            encoding: FieldEncoding::DirectU8 { max: 20 },
                        });
                    }
                    if let Some(dob_off) = schema.player_flat_dob_off {
                        match field {
                            "dob.day" => {
                                return Some(LiveAddr {
                                    address: ptr + dob_off as u64,
                                    encoding: FieldEncoding::U16 { max: 366 },
                                });
                            }
                            "dob.year" => {
                                return Some(LiveAddr {
                                    address: ptr + dob_off as u64 + 2,
                                    encoding: FieldEncoding::U16 { max: schema.age_reference_year.saturating_sub(11) },
                                });
                            }
                            "age" => {
                                return Some(LiveAddr {
                                    address: ptr + dob_off as u64 + 2,
                                    encoding: FieldEncoding::AgeFromDobYear,
                                });
                            }
                            _ => {}
                        }
                    }
                }
                if let Some(&(_, off, enc)) = schema.player_attr_offsets.iter().find(|&&(k, _, _)| k == field) {
                    return Some(LiveAddr { address: ptr + off as u64, encoding: enc });
                }
                None
            }
            Self::Staff { ptr, .. } => {
                if let Some(&(_, off, enc)) = schema.staff_attr_offsets.iter().find(|&&(k, _, _)| k == field) {
                    return Some(LiveAddr { address: ptr + off as u64, encoding: enc });
                }
                None
            }
            Self::Club { info_ptr, fin_ptr, bgt_ptr, stadium_ptr, .. } => {
                let fac = schema.club_facilities;
                match field {
                    "facilities.youth" if valid_ptr(info_ptr) => Some(LiveAddr { address: info_ptr + fac.youth as u64, encoding: FieldEncoding::DirectU8 { max: 20 } }),
                    "facilities.training" if valid_ptr(info_ptr) => Some(LiveAddr { address: info_ptr + fac.training as u64, encoding: FieldEncoding::DirectU8 { max: 20 } }),
                    "facilities.medical" if valid_ptr(info_ptr) => Some(LiveAddr { address: info_ptr + fac.medical as u64, encoding: FieldEncoding::DirectU8 { max: 20 } }),
                    "facilities.recruitment" if valid_ptr(info_ptr) => Some(LiveAddr { address: info_ptr + fac.recruitment as u64, encoding: FieldEncoding::DirectU8 { max: 20 } }),
                    "finances.balance" if valid_ptr(fin_ptr) => Some(LiveAddr { address: fin_ptr + 0x14, encoding: FieldEncoding::I32 }),
                    "finances.transfer_budget" if valid_ptr(bgt_ptr) => Some(LiveAddr { address: bgt_ptr + 0x04, encoding: FieldEncoding::I32 }),
                    "finances.transfer_remaining" if valid_ptr(bgt_ptr) => Some(LiveAddr { address: bgt_ptr + 0x08, encoding: FieldEncoding::I32 }),
                    "finances.wage_budget" if valid_ptr(bgt_ptr) => Some(LiveAddr { address: bgt_ptr + 0x0C, encoding: FieldEncoding::I32 }),
                    "stadium.capacity" if valid_ptr(stadium_ptr) => Some(LiveAddr { address: stadium_ptr + 0x7C, encoding: FieldEncoding::U32 }),
                    "stadium.seated" if valid_ptr(stadium_ptr) => Some(LiveAddr { address: stadium_ptr + 0x80, encoding: FieldEncoding::U32 }),
                    "stadium.expansion" if valid_ptr(stadium_ptr) => Some(LiveAddr { address: stadium_ptr + 0x8C, encoding: FieldEncoding::U32 }),
                    _ => None,
                }
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct LiveAddr {
    address: u64,
    encoding: FieldEncoding,
}

impl LiveAddr {
    fn byte_len(&self) -> usize {
        match self.encoding {
            FieldEncoding::DirectU8 { .. } | FieldEncoding::EncodedU8 => 1,
            FieldEncoding::U16 { .. } | FieldEncoding::AgeFromDobYear => 2,
            FieldEncoding::I32 | FieldEncoding::U32 => 4,
        }
    }

    fn decode(&self, bytes: &[u8], age_ref_year: u16) -> Option<FieldValue> {
        match self.encoding {
            FieldEncoding::DirectU8 { .. } => Some(FieldValue::U8(*bytes.first()?)),
            FieldEncoding::EncodedU8 => Some(FieldValue::U8((*bytes.first()? as u16 + 2) as u8 / 5)),
            FieldEncoding::U16 { .. } => Some(FieldValue::I32(i32::from(u16::from_le_bytes(
                bytes.get(..2)?.try_into().ok()?,
            )))),
            FieldEncoding::AgeFromDobYear => {
                let yr = u16::from_le_bytes(bytes.get(..2)?.try_into().ok()?);
                if (1950..=2020).contains(&yr) {
                    Some(FieldValue::U8(age_ref_year.saturating_sub(yr).clamp(14, 60) as u8))
                } else {
                    None
                }
            }
            FieldEncoding::I32 => Some(FieldValue::I64(i64::from(i32::from_le_bytes(
                bytes.get(..4)?.try_into().ok()?,
            )))),
            FieldEncoding::U32 => Some(FieldValue::I64(i64::from(u32::from_le_bytes(
                bytes.get(..4)?.try_into().ok()?,
            )))),
        }
    }

    fn encode(&self, value: &FieldValue, age_ref_year: u16) -> Result<Vec<u8>, BackendError> {
        let num = value
            .as_f64()
            .ok_or_else(|| BackendError::Other("expected numeric value".into()))?;
        Ok(match self.encoding {
            FieldEncoding::DirectU8 { max } => {
                vec![num.round().clamp(0.0, f64::from(max)) as u8]
            }
            FieldEncoding::EncodedU8 => {
                let disp = num.round().clamp(1.0, 20.0) as u8;
                let raw = disp.saturating_mul(5).saturating_sub(2).min(98);
                vec![raw]
            }
            FieldEncoding::U16 { max } => {
                let v = num.round().clamp(0.0, f64::from(max)) as u16;
                v.to_le_bytes().to_vec()
            }
            FieldEncoding::AgeFromDobYear => {
                let age = num.round().clamp(14.0, 60.0) as u16;
                let yr = age_ref_year.saturating_sub(age).clamp(1950, age_ref_year.saturating_sub(11));
                yr.to_le_bytes().to_vec()
            }
            FieldEncoding::I32 => {
                let v = num
                    .round()
                    .clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32;
                v.to_le_bytes().to_vec()
            }
            FieldEncoding::U32 => {
                let v = num.round().clamp(0.0, f64::from(u32::MAX)) as u32;
                v.to_le_bytes().to_vec()
            }
        })
    }
}

struct LiveCache {
    players: Arc<Vec<Entity>>,
    staff: Arc<Vec<Entity>>,
    clubs: Arc<Vec<Entity>>,
    by_id: HashMap<EntityId, usize>,
    kind_by_id: HashMap<EntityId, EntityKind>,
    ptrs: HashMap<EntityId, LiveEntityPtrs>,
    /// Lightweight per-entity delta map so edits & freeze syncs NEVER trigger `Arc::make_mut`
    /// deep-clones of the 120k+ player vector (+600 MB RAM savings).
    overrides: HashMap<EntityId, BTreeMap<FieldPath, FieldValue>>,
    clubs_vec_data: u64,
}

pub struct Fm26LiveBackend {
    candidate: ProcessCandidate,
    base: u64,
    mode: BackendMode,
    pub schema: &'static GameSchema,
    cache: RwLock<LiveCache>,
    diagnostics: Vec<Diagnostic>,
    log: Option<DiagLog>,
    stale_vectors: AtomicBool,
    saving_paused: AtomicBool,
    save_pause_logged: AtomicBool,
    save_cooldown_until_ms: std::sync::atomic::AtomicU64,
}

fn valid_ptr(p: u64) -> bool {
    (0x1_0000..0x7FFF_FFFF_FFFF).contains(&p)
}

fn read_u64(pid: u32, addr: u64) -> Option<u64> {
    let mut bytes = [0u8; 8];
    read_memory_into(pid, addr, &mut bytes).ok()?;
    Some(u64::from_le_bytes(bytes))
}

fn read_u32(pid: u32, addr: u64) -> Option<u32> {
    let mut bytes = [0u8; 4];
    read_memory_into(pid, addr, &mut bytes).ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn read_fm_string(pid: u32, ptr: u64, memo: &mut HashMap<u64, String>) -> Option<String> {
    if !valid_ptr(ptr) {
        return None;
    }
    if let Some(cached) = memo.get(&ptr) {
        return Some(cached.clone());
    }
    let len = read_u32(pid, ptr)? as usize;
    if len == 0 || len > 180 {
        return None;
    }
    let bytes = read_memory(pid, ptr + 4, len).ok()?;
    let s = String::from_utf8(bytes).ok()?;
    memo.insert(ptr, s.clone());
    Some(s)
}

fn read_sub_name(pid: u32, ptr: u64, memo: &mut HashMap<u64, String>) -> Option<String> {
    if !valid_ptr(ptr) {
        return None;
    }
    let p0 = read_u64(pid, ptr)?;
    read_fm_string(pid, p0, memo)
}

fn slice_u64(buf: &[u8], off: usize) -> u64 {
    buf.get(off..off + 8)
        .and_then(|s| s.try_into().ok())
        .map(u64::from_le_bytes)
        .unwrap_or(0)
}

fn slice_u32(buf: &[u8], off: usize) -> u32 {
    buf.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map(u32::from_le_bytes)
        .unwrap_or(0)
}

fn slice_i32(buf: &[u8], off: usize) -> i32 {
    buf.get(off..off + 4)
        .and_then(|s| s.try_into().ok())
        .map(i32::from_le_bytes)
        .unwrap_or(0)
}

fn slice_u16(buf: &[u8], off: usize) -> u16 {
    buf.get(off..off + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_le_bytes)
        .unwrap_or(0)
}

fn read_array_ptrs(pid: u32, base: u64, rva_data: u64, rva_end: u64) -> anyhow::Result<Vec<u64>> {
    let hdr = read_memory(pid, base + rva_data, 16)?;
    let _ = rva_end;
    let data = u64::from_le_bytes(hdr[..8].try_into().unwrap());
    let end = u64::from_le_bytes(hdr[8..16].try_into().unwrap());
    anyhow::ensure!(valid_ptr(data) && valid_ptr(end) && end >= data, "invalid entity vector header");
    let bytes_len = (end - data) as usize;
    anyhow::ensure!(bytes_len % 8 == 0 && bytes_len / 8 < 2_000_000, "unexpected entity vector length");
    let raw = read_memory(pid, data, bytes_len)?;
    Ok(raw
        .chunks_exact(8)
        .map(|c| u64::from_le_bytes(c.try_into().unwrap()))
        .collect())
}

fn load_live_cache(
    pid: u32,
    base: u64,
    read_write: bool,
    schema: &GameSchema,
) -> anyhow::Result<(LiveCache, Vec<Diagnostic>)> {
    let mut name_memo: HashMap<u64, String> = HashMap::with_capacity(16_384);
    let mut comp_name_memo: HashMap<u64, String> = HashMap::with_capacity(2_048);
    let mut club_name_by_ptr: HashMap<u64, String> = HashMap::with_capacity(8_192);
    let mut club_league_by_ptr: HashMap<u64, String> = HashMap::with_capacity(8_192);

    let read_team_division = |team_ptr: u64,
                              comp_memo: &mut HashMap<u64, String>,
                              n_memo: &mut HashMap<u64, String>|
     -> Option<String> {
        if !valid_ptr(team_ptr) {
            return None;
        }
        let comp_ptr = read_u64(pid, team_ptr + 0x50)?;
        if !valid_ptr(comp_ptr) {
            return None;
        }
        if let Some(cached) = comp_memo.get(&comp_ptr) {
            return (!cached.is_empty()).then(|| cached.clone());
        }
        let name = read_u64(pid, comp_ptr + 0x40)
            .and_then(|sp| read_fm_string(pid, sp, n_memo))
            .unwrap_or_default();
        comp_memo.insert(comp_ptr, name.clone());
        (!name.is_empty()).then_some(name)
    };

    let mut players = Vec::new();
    let mut staff = Vec::new();
    let mut clubs = Vec::new();
    let mut by_id = HashMap::new();
    let mut kind_by_id = HashMap::new();
    let mut ptrs_map: HashMap<EntityId, LiveEntityPtrs> = HashMap::new();

    let mut player_vbptr_cache: HashMap<u64, usize> = HashMap::with_capacity(8);

    // 1. Load Clubs (so we can map club pointers to names cleanly).
    let club_ptrs = read_array_ptrs(pid, base, schema.rva_clubs_data, schema.rva_clubs_end)?;
    for (idx, ptr) in club_ptrs.iter().copied().enumerate() {
        if !valid_ptr(ptr) {
            continue;
        }
        let Ok(buf) = read_memory(pid, ptr, schema.club_read_size) else { continue };
        let name = read_fm_string(pid, slice_u64(&buf, 0xC0), &mut name_memo)
            .or_else(|| read_fm_string(pid, slice_u64(&buf, 0xC8), &mut name_memo));
        let Some(name) = name else { continue };
        if name.trim().is_empty() {
            continue;
        }
        club_name_by_ptr.insert(ptr, name.clone());

        let uid = slice_u32(&buf, 0x0C);
        let id = EntityId(TAG_CLUB | (idx as u32));
        let mut fields = BTreeMap::new();
        fields.insert(FieldPath::from_static("uid"), FieldValue::I64(i64::from(uid)));

        // Read the club's current live division and home stadium from its senior team:
        // club+0x18 -> team_vec[0] (senior_team) -> +0x50 (division), +0x78 (stadium).
        let mut stadium_ptr = 0u64;
        let team_vec = slice_u64(&buf, 0x18);
        if valid_ptr(team_vec) {
            if let Some(senior_team) = read_u64(pid, team_vec) {
                if let Some(league) = read_team_division(senior_team, &mut comp_name_memo, &mut name_memo) {
                    club_league_by_ptr.insert(ptr, league.clone());
                    fields.insert(FieldPath::from_static("league"), FieldValue::String(league));
                }
                if let Some(st_ptr) = read_u64(pid, senior_team + 0x78).filter(|&p| valid_ptr(p)) {
                    if let Ok(sbuf) = read_memory(pid, st_ptr, 0x94) {
                        stadium_ptr = st_ptr;
                        if let Some(sname) = read_fm_string(pid, slice_u64(&sbuf, 0x40), &mut name_memo) {
                            fields.insert(FieldPath::from_static("stadium.name"), FieldValue::String(sname));
                        }
                        fields.insert(FieldPath::from_static("stadium.capacity"), FieldValue::I64(i64::from(slice_u32(&sbuf, 0x7C))));
                        fields.insert(FieldPath::from_static("stadium.seated"), FieldValue::I64(i64::from(slice_u32(&sbuf, 0x80))));
                        fields.insert(FieldPath::from_static("stadium.expansion"), FieldValue::I64(i64::from(slice_u32(&sbuf, 0x8C))));
                    }
                }
            }
        }

        let info_ptr = slice_u64(&buf, 0x100);
        if valid_ptr(info_ptr) {
            let fac = schema.club_facilities;
            let info_read_len = fac.youth.max(fac.training).max(fac.medical).max(fac.recruitment) + 4;
            if let Ok(ibuf) = read_memory(pid, info_ptr, info_read_len) {
                for (key, off) in [
                    ("facilities.youth", fac.youth),
                    ("facilities.training", fac.training),
                    ("facilities.medical", fac.medical),
                    ("facilities.recruitment", fac.recruitment),
                ] {
                    if let Some(&v) = ibuf.get(off) {
                        if (1..=20).contains(&v) {
                            fields.insert(FieldPath::from_static(key), FieldValue::U8(v));
                        }
                    }
                }
            }
        }

        let fin_ptr_raw = slice_u64(&buf, 0x150);
        let mut fin_ptr = 0u64;
        let mut valid_bgt_ptr = 0u64;
        if valid_ptr(fin_ptr_raw) {
            if let Ok(fbuf) = read_memory(pid, fin_ptr_raw, 0x50) {
                let bgt_ptr = slice_u64(&fbuf, 0x48);
                let mut bgt_suspicious = false;
                if valid_ptr(bgt_ptr) {
                    if let Ok(bbuf) = read_memory(pid, bgt_ptr, 0x14) {
                        if is_valid_club_bgt_buf(&bbuf, uid) {
                            valid_bgt_ptr = bgt_ptr;
                            let tb = slice_i32(&bbuf, 0x04);
                            let tr = slice_i32(&bbuf, 0x08);
                            let wb = slice_i32(&bbuf, 0x0C);
                            fields.insert(FieldPath::from_static("finances.transfer_budget"), FieldValue::I64(i64::from(tb)));
                            fields.insert(FieldPath::from_static("finances.transfer_remaining"), FieldValue::I64(i64::from(tr)));
                            fields.insert(FieldPath::from_static("finances.wage_budget"), FieldValue::I64(i64::from(wb)));
                        } else if looks_like_64bit_ptr_at(&bbuf, 0x00) || looks_like_64bit_ptr_at(&bbuf, 0x08) {
                            bgt_suspicious = true;
                        }
                    }
                }
                if is_valid_club_fin_buf(&fbuf) {
                    let bal = slice_i32(&fbuf, 0x14);
                    // Skip placeholder/enum-like balances (0..=10) on clubs whose budget pointer
                    // actually points to a live 64-bit DLL/vtable struct (non-standard club layout).
                    if !(bgt_suspicious && (0..=10).contains(&bal)) {
                        fin_ptr = fin_ptr_raw;
                        fields.insert(FieldPath::from_static("finances.balance"), FieldValue::I64(i64::from(bal)));
                    }
                }
            }
        }

        let pos = clubs.len();
        by_id.insert(id, pos);
        kind_by_id.insert(id, EntityKind::Club);
        ptrs_map.insert(id, LiveEntityPtrs::Club { uid, ptr, info_ptr, fin_ptr, bgt_ptr: valid_bgt_ptr, stadium_ptr });
        clubs.push(Entity {
            id,
            kind: EntityKind::Club,
            name,
            fields,
        });
    }

    // 2. Load Players.
    let player_ptrs = read_array_ptrs(pid, base, schema.rva_players_data, schema.rva_players_end)?;
    let mut team_club_memo: HashMap<u64, (String, String)> = HashMap::with_capacity(8_192);
    for (idx, ptr) in player_ptrs.iter().copied().enumerate() {
        if !valid_ptr(ptr) {
            continue;
        }
        let Ok(buf) = read_memory(pid, ptr, schema.player_struct_size) else { continue };
        let ca = slice_u16(&buf, schema.player_ca_off);
        let pa = slice_u16(&buf, schema.player_pa_off);
        if ca > 200 || pa > 200 || (ca == 0 && pa == 0) {
            continue;
        }
        // Prefer short EA/eFootball-style display name from sub-records (e.g. "Harry Kane", "Lamine Yamal")
        // over full legal birth name in p_name (+0x2C8, e.g. "Harry Edward Kane").
        let short_name = {
            let f = read_sub_name(pid, slice_u64(&buf, 0x2D8), &mut name_memo).unwrap_or_default();
            let l = read_sub_name(pid, slice_u64(&buf, 0x2E0), &mut name_memo).unwrap_or_default();
            let both = format!("{f} {l}").trim().to_owned();
            (!both.is_empty()).then_some(both)
        };
        let raw_name = short_name
            .or_else(|| read_fm_string(pid, slice_u64(&buf, 0x2C8), &mut name_memo))
            .or_else(|| {
                let f = read_sub_name(pid, slice_u64(&buf, 0x3D0), &mut name_memo).unwrap_or_default();
                let l = read_sub_name(pid, slice_u64(&buf, 0x3D8), &mut name_memo).unwrap_or_default();
                let both = format!("{f} {l}").trim().to_owned();
                (!both.is_empty()).then_some(both)
            })
            .or_else(|| read_fm_string(pid, slice_u64(&buf, 0x3C0), &mut name_memo));
        let Some(base_name) = raw_name else { continue };
        let person_off = read_player_person_off_with_cache(pid, ptr, &mut player_vbptr_cache)
            .unwrap_or_else(|| {
                if valid_ptr(slice_u64(&buf, 0x3D0)) || valid_ptr(slice_u64(&buf, 0x3D8)) {
                    0x3A8
                } else {
                    0x2B0
                }
            });

        let team_ptr = slice_u64(&buf, 0x130);
        let (club_name, league_name) = if valid_ptr(team_ptr) {
            if let Some(cached) = team_club_memo.get(&team_ptr) {
                cached.clone()
            } else {
                let cptr_opt = read_u64(pid, team_ptr + 0x30);
                let cname = cptr_opt
                    .and_then(|cptr| {
                        club_name_by_ptr
                            .get(&cptr)
                            .cloned()
                            .or_else(|| read_u64(pid, cptr + 0xC0).and_then(|sp| read_fm_string(pid, sp, &mut name_memo)))
                    })
                    .unwrap_or_default();
                // Prefer the player's own team division (so B/U19 squads don't pollute the senior top flight),
                // falling back to the parent club's senior-team division if the player's team has no division ptr.
                let lname = read_team_division(team_ptr, &mut comp_name_memo, &mut name_memo)
                    .or_else(|| cptr_opt.and_then(|cptr| club_league_by_ptr.get(&cptr).cloned()))
                    .unwrap_or_default();
                team_club_memo.insert(team_ptr, (cname.clone(), lname.clone()));
                (cname, lname)
            }
        } else {
            (String::new(), String::new())
        };

        let display_name = if club_name.is_empty() {
            base_name
        } else {
            format!("{base_name} ({club_name})")
        };

        let puid = slice_u32(&buf, schema.player_uid_off);
        let id = EntityId(TAG_PLAYER | (idx as u32));
        let mut fields = BTreeMap::new();
        fields.insert(FieldPath::from_static("uid"), FieldValue::I64(i64::from(puid)));
        if !club_name.is_empty() {
            fields.insert(FieldPath::from_static("club_name"), FieldValue::String(club_name));
        }
        if !league_name.is_empty() {
            fields.insert(FieldPath::from_static("league"), FieldValue::String(league_name));
        }
        if schema.player_uses_vbptr {
            // Live nationality: person_base+0x40 -> nation_ptr+0x18 -> FmString
            if person_off + 0x48 <= buf.len() {
                let nation_ptr = slice_u64(&buf, person_off + 0x40);
                if valid_ptr(nation_ptr) {
                    if let Some(nname) = read_u64(pid, nation_ptr + 0x18).and_then(|sp| read_fm_string(pid, sp, &mut name_memo)) {
                        fields.insert(FieldPath::from_static("nationality"), FieldValue::String(nname));
                    }
                }
            }
            // Hidden attributes: person_base+0x48..0x4F
            if person_off + 0x50 <= buf.len() && !looks_like_ptr_u64(slice_u64(&buf, person_off + 0x48)) {
                let all_scalar = schema
                    .player_person_hidden_offsets
                    .iter()
                    .all(|&(_, rel)| buf[person_off + rel] <= 20);
                if all_scalar {
                    for &(key, rel) in schema.player_person_hidden_offsets {
                        fields.insert(FieldPath::from_static(key), FieldValue::U8(buf[person_off + rel]));
                    }
                }
            }
            // Date of birth: person_base+0x60..0x63
            if person_off + 0x64 <= buf.len() && !looks_like_ptr_u64(slice_u64(&buf, person_off + 0x60)) {
                let dob_day = slice_u16(&buf, person_off + 0x60);
                let dob_year = slice_u16(&buf, person_off + 0x62);
                if (1950..=2020).contains(&dob_year) {
                    if (1..=366).contains(&dob_day) {
                        fields.insert(FieldPath::from_static("dob.day"), FieldValue::I32(i32::from(dob_day)));
                    }
                    fields.insert(FieldPath::from_static("dob.year"), FieldValue::I32(i32::from(dob_year)));
                    let age = schema.age_reference_year.saturating_sub(dob_year).clamp(14, 60) as u8;
                    fields.insert(FieldPath::from_static("age"), FieldValue::U8(age));
                }
            }
        } else {
            // Flat FM24 hidden personality block & DOB offsets.
            if let Some(h_base) = schema.player_flat_hidden_off {
                if h_base + 8 <= buf.len() && !looks_like_ptr_u64(slice_u64(&buf, h_base)) {
                    let all_scalar = schema
                        .player_person_hidden_offsets
                        .iter()
                        .all(|&(_, off)| buf.get(off).is_some_and(|&b| b <= 20));
                    if all_scalar {
                        for &(key, off) in schema.player_person_hidden_offsets {
                            fields.insert(FieldPath::from_static(key), FieldValue::U8(buf[off]));
                        }
                    }
                }
            }
            if let Some(dob_off) = schema.player_flat_dob_off {
                if dob_off + 4 <= buf.len() {
                    let dob_day = slice_u16(&buf, dob_off);
                    let dob_year = slice_u16(&buf, dob_off + 2);
                    if (1950..=2020).contains(&dob_year) {
                        if (1..=366).contains(&dob_day) {
                            fields.insert(FieldPath::from_static("dob.day"), FieldValue::I32(i32::from(dob_day)));
                        }
                        fields.insert(FieldPath::from_static("dob.year"), FieldValue::I32(i32::from(dob_year)));
                        let age = schema.age_reference_year.saturating_sub(dob_year).clamp(14, 60) as u8;
                        fields.insert(FieldPath::from_static("age"), FieldValue::U8(age));
                    }
                }
            }
        }

        for &(key, off, enc) in schema.player_attr_offsets {
            let la = LiveAddr {
                address: ptr + off as u64,
                encoding: enc,
            };
            let slice = match enc {
                FieldEncoding::DirectU8 { .. } | FieldEncoding::EncodedU8 => buf.get(off..off + 1),
                FieldEncoding::U16 { .. } | FieldEncoding::AgeFromDobYear => buf.get(off..off + 2),
                FieldEncoding::I32 | FieldEncoding::U32 => buf.get(off..off + 4),
            };
            if let Some(s) = slice {
                if let Some(val) = la.decode(s, schema.age_reference_year) {
                    fields.insert(FieldPath::from_static(key), val);
                }
            }
        }

        let pos = players.len();
        by_id.insert(id, pos);
        kind_by_id.insert(id, EntityKind::Player);
        ptrs_map.insert(id, LiveEntityPtrs::Player { uid: puid, ptr, person_off: if schema.player_uses_vbptr { person_off } else { 0 } });
        players.push(Entity {
            id,
            kind: EntityKind::Player,
            name: display_name,
            fields,
        });
    }

    // Sort players by CA descending so top stars appear first in the UI immediately.
    players.sort_by(|a, b| {
        let ca_b = b.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let ca_a = a.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
        ca_b.total_cmp(&ca_a)
    });
    for (i, p) in players.iter().enumerate() {
        by_id.insert(p.id, i);
    }

    // 3. Load Staff.
    let staff_ptrs = read_array_ptrs(pid, base, schema.rva_staff_data, schema.rva_staff_end)?;
    for (idx, ptr) in staff_ptrs.iter().copied().enumerate() {
        if !valid_ptr(ptr) {
            continue;
        }
        let Ok(buf) = read_memory(pid, ptr, schema.staff_struct_size) else { continue };
        let short_staff_name = {
            let f = read_sub_name(pid, slice_u64(&buf, 0x150), &mut name_memo).unwrap_or_default();
            let l = read_sub_name(pid, slice_u64(&buf, 0x158), &mut name_memo).unwrap_or_default();
            let both = format!("{f} {l}").trim().to_owned();
            (!both.is_empty()).then_some(both)
        };
        let name = short_staff_name.or_else(|| read_fm_string(pid, slice_u64(&buf, 0x140), &mut name_memo));
        let Some(name) = name else { continue };

        let suid = slice_u32(&buf, schema.staff_uid_off);
        let id = EntityId(TAG_STAFF | (idx as u32));
        let mut fields = BTreeMap::new();
        fields.insert(FieldPath::from_static("uid"), FieldValue::I64(i64::from(suid)));

        // Read staff roles from staff+0x1D0 only when it holds scalar 0..=20 ratings (read-only; never written).
        let role_ptr = slice_u64(&buf, 0x1D0);
        let mut best_role: (&'static str, u8) = ("Staff", 0);
        if valid_ptr(role_ptr) {
            if let Ok(rbuf) = read_memory(pid, role_ptr, 16) {
                let first_q = u64::from_le_bytes(rbuf[..8].try_into().unwrap());
                if !looks_like_ptr_u64(first_q) && rbuf.iter().all(|&b| b <= 20) {
                    for &(ridx, rkey, rlabel) in STAFF_ROLE_NAMES {
                        if let Some(&score) = rbuf.get(ridx) {
                            if (1..=20).contains(&score) {
                                fields.insert(FieldPath::from_static(rkey), FieldValue::U8(score));
                                if score > best_role.1 {
                                    best_role = (rlabel, score);
                                }
                            }
                        }
                    }
                }
            }
        }
        fields.insert(FieldPath::from_static("role"), FieldValue::String(best_role.0.to_owned()));

        // Resolve live staff club: staff+0x1A8 -> contract -> +0x10 -> team -> +0x30 -> club -> +0xC0 name.
        let contract_ptr = slice_u64(&buf, 0x1A8);
        if valid_ptr(contract_ptr) {
            if let Some(team_ptr) = read_u64(pid, contract_ptr + 0x10).filter(|&p| valid_ptr(p)) {
                let club_name = if let Some((cached, _)) = team_club_memo.get(&team_ptr) {
                    cached.clone()
                } else {
                    let cptr_opt = read_u64(pid, team_ptr + 0x30);
                    let cname = cptr_opt
                        .and_then(|cptr| {
                            club_name_by_ptr
                                .get(&cptr)
                                .cloned()
                                .or_else(|| read_u64(pid, cptr + 0xC0).and_then(|sp| read_fm_string(pid, sp, &mut name_memo)))
                        })
                        .unwrap_or_default();
                    let lname = read_team_division(team_ptr, &mut comp_name_memo, &mut name_memo)
                        .or_else(|| cptr_opt.and_then(|cptr| club_league_by_ptr.get(&cptr).cloned()))
                        .unwrap_or_default();
                    team_club_memo.insert(team_ptr, (cname.clone(), lname));
                    cname
                };
                if !club_name.is_empty() {
                    fields.insert(FieldPath::from_static("club_name"), FieldValue::String(club_name));
                }
            }
        }
        for &(key, off, enc) in schema.staff_attr_offsets {
            let la = LiveAddr {
                address: ptr + off as u64,
                encoding: enc,
            };
            let slice = match enc {
                FieldEncoding::DirectU8 { .. } | FieldEncoding::EncodedU8 => buf.get(off..off + 1),
                FieldEncoding::U16 { .. } | FieldEncoding::AgeFromDobYear => buf.get(off..off + 2),
                FieldEncoding::I32 | FieldEncoding::U32 => buf.get(off..off + 4),
            };
            if let Some(s) = slice {
                if let Some(val) = la.decode(s, schema.age_reference_year) {
                    fields.insert(FieldPath::from_static(key), val);
                }
            }
        }
        let pos = staff.len();
        by_id.insert(id, pos);
        kind_by_id.insert(id, EntityKind::Staff);
        ptrs_map.insert(id, LiveEntityPtrs::Staff { uid: suid, ptr });
        staff.push(Entity {
            id,
            kind: EntityKind::Staff,
            name,
            fields,
        });
    }
    staff.sort_by(|a, b| {
        let ca_b = b.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let ca_a = a.field("attributes.ca").and_then(FieldValue::as_f64).unwrap_or(0.0);
        ca_b.total_cmp(&ca_a)
    });
    for (i, s) in staff.iter().enumerate() {
        by_id.insert(s.id, i);
    }

    clubs.sort_by(|a, b| {
        let bal_b = b.field("finances.balance").and_then(FieldValue::as_f64).unwrap_or(0.0);
        let bal_a = a.field("finances.balance").and_then(FieldValue::as_f64).unwrap_or(0.0);
        bal_b.total_cmp(&bal_a)
    });
    for (i, c) in clubs.iter().enumerate() {
        by_id.insert(c.id, i);
    }

    let mut diags = crate::env_check::diagnostics(Some(pid));
    diags.push(Diagnostic {
        severity: if schema.tier == VerificationTier::Verified { "info".into() } else { "warning".into() },
        message: format!(
            "Attached to live {} [{}] PID {pid} ({} players, {} clubs, {} staff) — mode: {}.",
            schema.version.short_label(),
            schema.tier.label(),
            players.len(),
            clubs.len(),
            staff.len(),
            if read_write { "LIVE R/W" } else { "LIVE R/O" }
        ),
        remediation: (schema.tier != VerificationTier::Verified).then(|| {
            format!(
                "{} schema is {}. Read-Only is default; enable Experimental R/W only on a backed-up save.",
                schema.version.short_label(),
                schema.tier.label()
            )
        }),
    });

    drop(name_memo);
    drop(comp_name_memo);
    drop(club_name_by_ptr);
    drop(club_league_by_ptr);
    drop(team_club_memo);
    // Return temporary loader arenas to the OS immediately.
    unsafe {
        libc::malloc_trim(0);
    }

    let clubs_vec_data = read_u64(pid, base + schema.rva_clubs_data).unwrap_or(0);

    Ok((
        LiveCache {
            players: Arc::new(players),
            staff: Arc::new(staff),
            clubs: Arc::new(clubs),
            by_id,
            kind_by_id,
            ptrs: ptrs_map,
            overrides: HashMap::new(),
            clubs_vec_data,
        },
        diags,
    ))
}

impl Fm26LiveBackend {
    pub fn attach(candidate: ProcessCandidate, read_write: bool) -> anyhow::Result<Self> {
        Self::attach_with_options(candidate, read_write, false, None)
    }

    pub fn attach_with_log(
        candidate: ProcessCandidate,
        read_write: bool,
        log: Option<DiagLog>,
    ) -> anyhow::Result<Self> {
        Self::attach_with_options(candidate, read_write, false, log)
    }

    pub fn attach_with_options(
        candidate: ProcessCandidate,
        read_write: bool,
        allow_experimental_writes: bool,
        log: Option<DiagLog>,
    ) -> anyhow::Result<Self> {
        let game = candidate.game_version.unwrap_or(GameVersion::Fm26);
        let schema = schema_for(game);
        let effective_rw = effective_read_write(read_write, schema.tier, allow_experimental_writes);
        let base = candidate
            .module_base
            .ok_or_else(|| anyhow::anyhow!("{} is not mapped in PID {}", game.module_name(), candidate.pid))?;
        let (cache, diagnostics) = load_live_cache(candidate.pid, base, effective_rw, schema)?;
        anyhow::ensure!(
            !cache.players.is_empty() && !cache.clubs.is_empty(),
            "{} entity arrays returned empty — is a save loaded in the game?",
            game.short_label()
        );
        if let Some(l) = &log {
            if read_write && !effective_rw {
                l.warn(
                    "Game Link",
                    format!(
                        "{} schema is {} — attached in safe READ-ONLY mode.",
                        game.short_label(),
                        schema.tier.label()
                    ),
                    "Back up your save and enable 'Allow Experimental R/W' on the Dashboard only if you want to test writes.",
                );
            }
            l.ok(
                "Game Link",
                format!(
                    "Attached to {} [{}] PID {} ({}) — {} players, {} clubs, {} staff (base {base:#x})",
                    game.short_label(),
                    schema.tier.label(),
                    candidate.pid,
                    if effective_rw { "LIVE R/W" } else { "LIVE R/O" },
                    cache.players.len(),
                    cache.clubs.len(),
                    cache.staff.len()
                ),
            );
        }
        Ok(Self {
            candidate,
            base,
            mode: if effective_rw {
                BackendMode::LiveReadWrite
            } else {
                BackendMode::LiveReadOnly
            },
            schema,
            cache: RwLock::new(cache),
            diagnostics,
            log,
            stale_vectors: AtomicBool::new(false),
            saving_paused: AtomicBool::new(false),
            save_pause_logged: AtomicBool::new(false),
            save_cooldown_until_ms: std::sync::atomic::AtomicU64::new(0),
        })
    }

    pub fn game_version(&self) -> GameVersion {
        self.schema.version
    }

    pub fn verification_tier(&self) -> VerificationTier {
        self.schema.tier
    }

    pub fn age_reference_year(&self) -> u16 {
        self.schema.age_reference_year
    }

    /// Returns `true` when FM26 currently has a save/temp descriptor open for write OR is within
    /// the post-save cooldown window while multi-phase save renaming/flushing finishes.
    fn is_save_busy_or_cooling(&self) -> bool {
        let now = monotonic_ms();
        if is_fm_saving_now(self.candidate.pid) {
            self.save_cooldown_until_ms
                .store(now.saturating_add(SAVE_COOLDOWN_MS), Ordering::Relaxed);
            return true;
        }
        now < self.save_cooldown_until_ms.load(Ordering::Relaxed)
    }

    pub fn base(&self) -> u64 {
        self.base
    }

    /// Checks whether FM26 still has its entity vectors mapped at the expected base and hasn't
    /// exited to the main menu or reloaded another save.
    fn check_tables_alive(&self, expected_clubs_data: u64) -> Result<(), &'static str> {
        let Ok(phdr) = read_memory(self.candidate.pid, self.base + self.schema.rva_players_data, 16) else {
            return Err("Game process memory unreadable (game closed?)");
        };
        let p_data = slice_u64(&phdr, 0);
        let p_end = slice_u64(&phdr, 8);
        if !valid_ptr(p_data) || !valid_ptr(p_end) || p_end <= p_data {
            return Err("Player table unloaded (returned to main menu or loading save)");
        }
        let Ok(chdr) = read_memory(self.candidate.pid, self.base + self.schema.rva_clubs_data, 16) else {
            return Err("Club table unreadable");
        };
        let c_data = slice_u64(&chdr, 0);
        let c_end = slice_u64(&chdr, 8);
        if !valid_ptr(c_data) || !valid_ptr(c_end) || c_end <= c_data {
            return Err("FM26 club table unloaded (save closed or reloading)");
        }
        if expected_clubs_data != 0 && c_data != expected_clubs_data {
            return Err("FM26 reloaded or switched saves (club table pointer moved)");
        }
        Ok(())
    }
}

impl GameBackend for Fm26LiveBackend {
    fn mode(&self) -> BackendMode {
        self.mode
    }

    fn attachment(&self) -> Option<AttachmentInfo> {
        let info = self.candidate.plugin_info.as_ref();
        Some(AttachmentInfo {
            pid: Some(self.candidate.pid),
            process_name: self
                .candidate
                .executable
                .file_name()
                .map(|n| n.to_string_lossy().into_owned()),
            module_path: self
                .candidate
                .plugin_path
                .as_ref()
                .map(|p| p.display().to_string()),
            image_size: info.map(|p| p.size_of_image),
            timestamp: info.map(|p| p.time_date_stamp),
            product_version: info.and_then(|p| p.product_version.clone()),
        })
    }

    fn diagnostics(&self) -> Vec<Diagnostic> {
        self.diagnostics.clone()
    }

    fn list_entities(&self, kind: EntityKind) -> Result<Vec<Entity>, BackendError> {
        let cache = self.cache.read().map_err(|e| BackendError::Other(e.to_string()))?;
        let mut vec = match kind {
            EntityKind::Player => (*cache.players).clone(),
            EntityKind::Staff => (*cache.staff).clone(),
            EntityKind::Club => (*cache.clubs).clone(),
        };
        if !cache.overrides.is_empty() {
            for entity in &mut vec {
                if let Some(ovr) = cache.overrides.get(&entity.id) {
                    for (k, v) in ovr {
                        entity.fields.insert(k.clone(), v.clone());
                    }
                }
            }
        }
        Ok(vec)
    }

    fn list_entities_arc(&self, kind: EntityKind) -> Result<Arc<Vec<Entity>>, BackendError> {
        let cache = self.cache.read().map_err(|e| BackendError::Other(e.to_string()))?;
        Ok(match kind {
            EntityKind::Player => Arc::clone(&cache.players),
            EntityKind::Staff => Arc::clone(&cache.staff),
            EntityKind::Club => Arc::clone(&cache.clubs),
        })
    }

    fn entity_count(&self, kind: EntityKind) -> usize {
        self.cache.read().map(|cache| match kind {
            EntityKind::Player => cache.players.len(),
            EntityKind::Staff => cache.staff.len(),
            EntityKind::Club => cache.clubs.len(),
        }).unwrap_or(0)
    }

    fn get_entity(&self, id: EntityId) -> Result<Entity, BackendError> {
        let cache = self.cache.read().map_err(|e| BackendError::Other(e.to_string()))?;
        let kind = *cache.kind_by_id.get(&id).ok_or(BackendError::NotFound(id))?;
        let idx = *cache.by_id.get(&id).ok_or(BackendError::NotFound(id))?;
        let mut entity = match kind {
            EntityKind::Player => cache.players.get(idx),
            EntityKind::Staff => cache.staff.get(idx),
            EntityKind::Club => cache.clubs.get(idx),
        }
        .cloned()
        .ok_or(BackendError::NotFound(id))?;
        if let Some(ovr) = cache.overrides.get(&id) {
            for (k, v) in ovr {
                entity.fields.insert(k.clone(), v.clone());
            }
        }
        Ok(entity)
    }

    fn read_fields(
        &self,
        id: EntityId,
        fields: &[FieldPath],
    ) -> Result<BTreeMap<FieldPath, FieldValue>, BackendError> {
        let cached_ptrs = {
            let cache = self.cache.read().map_err(|e| BackendError::Other(e.to_string()))?;
            *cache.ptrs.get(&id).ok_or(BackendError::NotFound(id))?
        };
        let eptrs = cached_ptrs
            .verify_and_refresh(self.candidate.pid, self.schema)
            .map_err(BackendError::Other)?;
        let mut out = BTreeMap::new();
        for fp in fields {
            let la = eptrs
                .resolve(fp.as_str(), self.schema)
                .ok_or_else(|| BackendError::FieldNotFound(fp.clone()))?;
            let bytes = read_memory(self.candidate.pid, la.address, la.byte_len())
                .map_err(|e| BackendError::Other(e.to_string()))?;
            let val = la
                .decode(&bytes, self.schema.age_reference_year)
                .ok_or_else(|| BackendError::InvalidValue(fp.clone()))?;
            out.insert(fp.clone(), val);
        }
        Ok(out)
    }

    fn apply_changes(
        &self,
        id: EntityId,
        expected: &BTreeMap<FieldPath, FieldValue>,
        changes: &BTreeMap<FieldPath, FieldValue>,
    ) -> Result<(), BackendError> {
        self.apply_batch(&[(id, (expected.clone(), changes.clone()))].into())
    }

    fn needs_resync(&self) -> bool {
        self.stale_vectors.load(Ordering::Relaxed)
    }

    fn is_saving_paused(&self) -> bool {
        self.saving_paused.load(Ordering::Relaxed)
    }

    fn apply_batch(
        &self,
        batch: &BTreeMap<EntityId, (BTreeMap<FieldPath, FieldValue>, BTreeMap<FieldPath, FieldValue>)>,
    ) -> Result<(), BackendError> {
        if self.mode != BackendMode::LiveReadWrite {
            return Err(BackendError::ReadOnly(self.mode));
        }
        if self.stale_vectors.load(Ordering::Relaxed) {
            return Err(BackendError::Other(
                "FM26 memory pointers changed since attach — Re-sync Game Memory before editing to protect your save.".into(),
            ));
        }
        if self.is_save_busy_or_cooling() {
            if let Some(l) = &self.log {
                l.warn(
                    "Save Guard",
                    "Blocked manual edit while FM26 is actively saving a .fm file",
                    "Wait for FM26 to finish saving, then apply your edit again.",
                );
            }
            return Err(BackendError::Other(
                "FM26 is currently writing a .fm save file — wait until saving finishes.".into(),
            ));
        }

        let clubs_vec_data = self
            .cache
            .read()
            .map_err(|e| BackendError::Other(e.to_string()))?
            .clubs_vec_data;
        if let Err(reason) = self.check_tables_alive(clubs_vec_data) {
            self.stale_vectors.store(true, Ordering::Relaxed);
            if let Some(l) = &self.log {
                l.error(
                    "Save Guard",
                    format!("Blocked batch write: {reason}"),
                    "Your live FM26 database shifted or reloaded. Re-sync Game Memory to safely refresh pointers.",
                );
            }
            return Err(BackendError::Other(reason.into()));
        }

        // Phase 1: Snapshot pointers briefly, verify each entity UID + live sub-pointers, & stage raw writes.
        let snapshot: Vec<(EntityId, LiveEntityPtrs, &BTreeMap<FieldPath, FieldValue>, &BTreeMap<FieldPath, FieldValue>)> = {
            let cache = self.cache.read().map_err(|e| BackendError::Other(e.to_string()))?;
            let mut list = Vec::with_capacity(batch.len());
            for (id, (expected, updated)) in batch {
                let eptrs = *cache.ptrs.get(id).ok_or(BackendError::NotFound(*id))?;
                list.push((*id, eptrs, expected, updated));
            }
            list
        };

        let mut staged: Vec<(EntityId, FieldPath, LiveAddr, Vec<u8>, Vec<u8>, FieldValue)> = Vec::new();
        let mut refreshed_ptrs: Vec<(EntityId, LiveEntityPtrs)> = Vec::new();
        for (id, cached_ptrs, expected, updated) in snapshot {
            let eptrs = match cached_ptrs.verify_and_refresh(self.candidate.pid, self.schema) {
                Ok(verified) => {
                    refreshed_ptrs.push((id, verified));
                    verified
                }
                Err(reason) => {
                    self.stale_vectors.store(true, Ordering::Relaxed);
                    if let Some(l) = &self.log {
                        l.error(
                            "Save Guard",
                            format!("Aborted write on entity #{}: {reason}", id.0),
                            "Pointer went stale (player retired or save reloaded). FMEditor blocked the write to avoid crashing FM26.",
                        );
                    }
                    return Err(BackendError::Other(format!("pointer verification failed: {reason}")));
                }
            };
            // Single-struct snapshot read: cuts ~60 separate `process_vm_readv` syscalls per player/staff
            // down to 1 stack read for every field inside the entity's main struct.
            let mut player_buf = [0u8; PLAYER_STRUCT_SIZE];
            let mut staff_buf = [0u8; STAFF_STRUCT_SIZE];
            let (main_base, main_slice): (u64, Option<&[u8]>) = match eptrs {
                LiveEntityPtrs::Player { ptr, .. } => {
                    if read_memory_into(self.candidate.pid, ptr, &mut player_buf).is_ok() {
                        (ptr, Some(&player_buf[..]))
                    } else {
                        (0, None)
                    }
                }
                LiveEntityPtrs::Staff { ptr, .. } => {
                    if read_memory_into(self.candidate.pid, ptr, &mut staff_buf).is_ok() {
                        (ptr, Some(&staff_buf[..]))
                    } else {
                        (0, None)
                    }
                }
                LiveEntityPtrs::Club { .. } => (0, None),
            };
            let mut field_buf = [0u8; 8];
            for (fp, new_val) in updated {
                let la = eptrs.resolve(fp.as_str(), self.schema).ok_or_else(|| BackendError::FieldNotFound(fp.clone()))?;
                let len = la.byte_len();
                let live_bytes: Vec<u8> = if let (Some(buf), Some(off)) = (
                    main_slice,
                    la.address.checked_sub(main_base).map(|d| d as usize),
                ) {
                    if off + len <= buf.len() {
                        buf[off..off + len].to_vec()
                    } else {
                        read_memory_into(self.candidate.pid, la.address, &mut field_buf[..len])
                            .map_err(|e| BackendError::Other(e.to_string()))?;
                        field_buf[..len].to_vec()
                    }
                } else if len <= field_buf.len() {
                    read_memory_into(self.candidate.pid, la.address, &mut field_buf[..len])
                        .map_err(|e| BackendError::Other(e.to_string()))?;
                    field_buf[..len].to_vec()
                } else {
                    read_memory(self.candidate.pid, la.address, len)
                        .map_err(|e| BackendError::Other(e.to_string()))?
                };
                let live_val = la
                    .decode(&live_bytes, self.schema.age_reference_year)
                    .ok_or_else(|| BackendError::InvalidValue(fp.clone()))?;
                if let Some(exp) = expected.get(fp) {
                    if &live_val != exp {
                        return Err(BackendError::VerificationFailed(fp.clone()));
                    }
                }
                let new_bytes = la.encode(new_val, self.schema.age_reference_year)?;
                if new_bytes != live_bytes {
                    let decoded_after = la
                        .decode(&new_bytes, self.schema.age_reference_year)
                        .unwrap_or_else(|| new_val.clone());
                    staged.push((id, fp.clone(), la, live_bytes, new_bytes, decoded_after));
                }
            }
        }

        // Phase 2: Write sequentially with rollback on failure.
        if let Some(l) = &self.log {
            if !staged.is_empty() {
                let preview: Vec<String> = staged
                    .iter()
                    .take(8)
                    .map(|(id, fp, la, orig, new_b, _)| {
                        format!("#{} {fp} @0x{:x} ({:?}->{:?})", id.0, la.address, orig, new_b)
                    })
                    .collect();
                let extra = staged.len().saturating_sub(8);
                let suffix = if extra > 0 { format!(" (+{extra} more)") } else { String::new() };
                l.info("Writes", format!("Writing {} live field(s): {}{suffix}", staged.len(), preview.join(", ")));
            }
        }
        for (idx, (id, fp, la, _, new_bytes, _)) in staged.iter().enumerate() {
            if let Err(err) = write_memory(self.candidate.pid, la.address, new_bytes) {
                for (_, _, rb_la, orig, _, _) in staged[..=idx].iter().rev() {
                    let _ = write_memory(self.candidate.pid, rb_la.address, orig);
                }
                if let Some(l) = &self.log {
                    l.error(
                        "Writes",
                        format!("Write failed on #{} ({fp}) and rolled back: {err}", id.0),
                        "Check that FM26 is running cleanly and re-sync pointers if needed.",
                    );
                }
                return Err(BackendError::Other(format!("live write failed (rolled back): {err}")));
            }
        }

        // Phase 3: Store updates in the lightweight `overrides` map (ZERO 120k-entity deep clones!).
        if !staged.is_empty() || !refreshed_ptrs.is_empty() {
            let mut cache = self.cache.write().map_err(|e| BackendError::Other(e.to_string()))?;
            for (id, p) in refreshed_ptrs {
                cache.ptrs.insert(id, p);
            }
            for (id, fp, _, _, _, new_val) in staged {
                cache.overrides.entry(id).or_default().insert(fp, new_val);
            }
        }
        Ok(())
    }

    fn enforce_freezes(&self, rules: &[FreezeRule]) -> usize {
        if self.mode != BackendMode::LiveReadWrite || rules.is_empty() {
            return 0;
        }
        if self.stale_vectors.load(Ordering::Relaxed) {
            return 0;
        }

        // Save Guard: Pause freeze enforcement immediately if FM26 currently has a `.fm` save/temp
        // file open for writing or is inside the post-save cooldown window.
        if self.is_save_busy_or_cooling() {
            self.saving_paused.store(true, Ordering::Relaxed);
            if !self.save_pause_logged.swap(true, Ordering::Relaxed) {
                if let Some(l) = &self.log {
                    l.info(
                        "Save Guard",
                        "Detected FM26 saving a .fm file — paused live attribute freeze writes automatically until saving finishes",
                    );
                }
            }
            return 0;
        }
        if self.saving_paused.swap(false, Ordering::Relaxed) {
            self.save_pause_logged.store(false, Ordering::Relaxed);
            if let Some(l) = &self.log {
                l.ok("Save Guard", "FM26 save completed — resumed live freeze protection");
            }
        }

        let (ptrs_snapshot, clubs_vec_data): (Vec<(EntityId, LiveEntityPtrs, Vec<&FreezeRule>)>, u64) = {
            let Ok(cache) = self.cache.read() else {
                return 0;
            };
            let mut by_entity: BTreeMap<EntityId, Vec<&FreezeRule>> = BTreeMap::new();
            for rule in rules {
                // Hard safety gate: NEVER apply legacy/unbound (`uid = None`) freeze rules to Live FM26.
                if rule.uid.is_some_and(|u| u > 0) {
                    by_entity.entry(rule.entity_id).or_default().push(rule);
                }
            }
            let snap = by_entity
                .into_iter()
                .filter_map(|(id, erules)| cache.ptrs.get(&id).copied().map(|p| (id, p, erules)))
                .collect();
            (snap, cache.clubs_vec_data)
        };

        if let Err(reason) = self.check_tables_alive(clubs_vec_data) {
            self.stale_vectors.store(true, Ordering::Relaxed);
            if let Some(l) = &self.log {
                l.error(
                    "Save Guard",
                    format!("Paused Freeze engine: {reason}"),
                    "FM26 reloaded or unloaded its database. FMEditor is refreshing live pointers safely so old addresses aren't written.",
                );
            }
            return 0;
        }

        let mut cache_updates: Vec<(EntityId, FieldPath, FieldValue)> = Vec::new();
        let mut refreshed_ptrs: Vec<(EntityId, LiveEntityPtrs)> = Vec::new();
        let mut restored_entities = 0usize;

        for (id, cached_ptrs, erules) in ptrs_snapshot {
            // Mandatory live UID & sub-pointer check BEFORE touching any bytes in game memory!
            let eptrs = match cached_ptrs.verify_and_refresh(self.candidate.pid, self.schema) {
                Ok(p) => {
                    refreshed_ptrs.push((id, p));
                    p
                }
                Err(reason) => {
                    self.stale_vectors.store(true, Ordering::Relaxed);
                    if let Some(l) = &self.log {
                        l.warn(
                            "Freeze",
                            format!("Stopped freeze write for entity #{}: {reason}", id.0),
                            "That entity moved or retired in FM26. Triggering safe live memory re-sync.",
                        );
                    }
                    break;
                }
            };

            let (main_base, main_buf) = match eptrs {
                LiveEntityPtrs::Player { ptr, .. } => {
                    let Ok(main) = read_memory(self.candidate.pid, ptr, PLAYER_STRUCT_SIZE) else { continue };
                    (ptr, Some(main))
                }
                LiveEntityPtrs::Staff { ptr, .. } => {
                    let Ok(main) = read_memory(self.candidate.pid, ptr, STAFF_STRUCT_SIZE) else { continue };
                    (ptr, Some(main))
                }
                LiveEntityPtrs::Club { .. } => (0, None),
            };

            let live_uid_i64 = i64::from(eptrs.uid());
            let mut entity_restored = false;
            for rule in erules {
                if rule.uid != Some(live_uid_i64) {
                    continue;
                }
                let Some(la) = eptrs.resolve(rule.field.as_str(), self.schema) else {
                    continue;
                };
                if !valid_ptr(la.address) {
                    continue;
                }
                let Ok(new_bytes) = la.encode(&rule.value, self.schema.age_reference_year) else {
                    continue;
                };
                let len = la.byte_len();
                let addr = la.address;

                let live_bytes = if let (Some(buf), Some(off)) = (main_buf.as_ref(), addr.checked_sub(main_base).map(|d| d as usize)) {
                    if off + len <= buf.len() {
                        buf[off..off + len].to_vec()
                    } else {
                        let Ok(b) = read_memory(self.candidate.pid, addr, len) else { continue };
                        b
                    }
                } else {
                    let Ok(b) = read_memory(self.candidate.pid, addr, len) else { continue };
                    b
                };

                let decoded_live = la.decode(&live_bytes, self.schema.age_reference_year);
                let needs_write = match la.encoding {
                    FieldEncoding::EncodedU8 => {
                        decoded_live.as_ref() != Some(&rule.value)
                            || live_bytes.first().copied().unwrap_or(0) < new_bytes.first().copied().unwrap_or(0)
                    }
                    _ => live_bytes != new_bytes,
                };

                if needs_write && write_memory(self.candidate.pid, addr, &new_bytes).is_ok() {
                    let decoded_after = la
                        .decode(&new_bytes, self.schema.age_reference_year)
                        .unwrap_or_else(|| rule.value.clone());
                    cache_updates.push((id, rule.field.clone(), decoded_after));
                    entity_restored = true;
                }
            }

            if entity_restored {
                restored_entities += 1;
            }
        }

        if !cache_updates.is_empty() || !refreshed_ptrs.is_empty() {
            if let Ok(mut cache) = self.cache.write() {
                for (id, p) in refreshed_ptrs {
                    cache.ptrs.insert(id, p);
                }
                for (id, fp, new_val) in cache_updates {
                    cache.overrides.entry(id).or_default().insert(fp, new_val);
                }
            }
        }

        restored_entities
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_person_offsets_map_to_verified_26_3_2_person_subobject() {
        let schema = schema_for(GameVersion::Fm26);
        let base_ptr = 0x7000_1000_0000u64;
        let p = LiveEntityPtrs::Player {
            uid: 123456,
            ptr: base_ptr,
            person_off: 0x3A8,
        };

        // Never collide with 0x2F8..0x2FF (vector*) or 0x310..0x312 (u16 vector*) or 0x348 (Date)
        let adap = p.resolve("attributes.hidden.adaptability", schema).expect("hidden.adaptability");
        assert_eq!(adap.address, base_ptr + 0x3F0);
        let cont = p.resolve("attributes.hidden.controversy", schema).expect("hidden.controversy");
        assert_eq!(cont.address, base_ptr + 0x3F7);
        let dob_day = p.resolve("dob.day", schema).expect("dob.day");
        assert_eq!(dob_day.address, base_ptr + 0x408);
        let dob_yr = p.resolve("dob.year", schema).expect("dob.year");
        assert_eq!(dob_yr.address, base_ptr + 0x40A);
        let age = p.resolve("age", schema).expect("age");
        assert_eq!(age.address, base_ptr + 0x40A);
        assert_eq!(age.decode(&1999u16.to_le_bytes(), schema.age_reference_year), Some(FieldValue::U8(27)));
        let wage = p.resolve("contract.wage", schema).expect("contract.wage");
        assert_eq!(wage.address, base_ptr + 0x0248);
        assert_eq!(p.resolve("attributes.hidden.injury_proneness", schema).unwrap().address, base_ptr + 0x018F);
        assert_eq!(p.resolve("reputation.home", schema).unwrap().address, base_ptr + 0x025E);
        assert_eq!(p.resolve("reputation.world", schema).unwrap().address, base_ptr + 0x0262);

        // Unverified / unsafe pointer-container fields stay strictly disabled in live writes
        assert!(p.resolve("traits_mask", schema).is_none());
        assert!(p.resolve("contract.expiry_year", schema).is_none());
        assert!(p.resolve("contract.years_remaining", schema).is_none());
        assert!(p.resolve("contract.signed_year", schema).is_none());
        assert!(p.resolve("contract.squad_status", schema).is_none());

        assert!(is_valid_player_person_off(0x3A8));
        assert!(is_valid_player_person_off(0x2B0));
        assert!(!is_valid_player_person_off(0x3E0));
        assert!(!is_valid_player_person_off(0x100));

        // Experimental safety gate: FM24/FM27 stay Read-Only unless opted in; Unverified never allows R/W.
        assert!(effective_read_write(true, VerificationTier::Verified, false));
        assert!(!effective_read_write(true, VerificationTier::Experimental, false));
        assert!(effective_read_write(true, VerificationTier::Experimental, true));
        assert!(!effective_read_write(true, VerificationTier::Unverified, true));
        assert!(!effective_read_write(false, VerificationTier::Verified, true));

        // Verify FM24 flat layout uses 2023 age reference year & direct hidden offsets.
        let s24 = schema_for(GameVersion::Fm24);
        let p24 = LiveEntityPtrs::Player { uid: 42, ptr: base_ptr, person_off: 0 };
        assert_eq!(p24.resolve("attributes.hidden.adaptability", s24).unwrap().address, base_ptr + 0x02F0);
        assert_eq!(p24.resolve("attributes.ca", s24).unwrap().address, base_ptr + 0x0200);
        let age24 = p24.resolve("age", s24).unwrap();
        assert_eq!(age24.address, base_ptr + 0x02BE);
        assert_eq!(age24.decode(&2000u16.to_le_bytes(), s24.age_reference_year), Some(FieldValue::U8(23)));
    }

    #[test]
    fn club_budget_guard_rejects_wine_dll_pointer_collision() {
        // Real crash repro from edits.jsonl: bgt_ptr + 0x04 held 28671 (0x0000_6FFF),
        // the high 32 bits of a live Wine/Proton 64-bit DLL pointer (0x0000_6FFF_D757_1230),
        // while +0x0C held unrelated data >= 5_000_000.
        let mut bogus_bgt = [0u8; 0x14];
        bogus_bgt[0x00..0x08].copy_from_slice(&0x0000_6FFF_D757_1230u64.to_le_bytes());
        bogus_bgt[0x08..0x0C].copy_from_slice(&0i32.to_le_bytes());
        bogus_bgt[0x0C..0x10].copy_from_slice(&8_500_000i32.to_le_bytes());
        assert!(!is_valid_club_bgt_buf(&bogus_bgt, 67_000));

        // Legitimate poor club with tb = 5_000 and zeroed flags must still pass.
        let mut valid_poor = [0u8; 0x14];
        valid_poor[0x00..0x04].copy_from_slice(&0u32.to_le_bytes());
        valid_poor[0x04..0x08].copy_from_slice(&5_000i32.to_le_bytes());
        valid_poor[0x08..0x0C].copy_from_slice(&2_500i32.to_le_bytes());
        valid_poor[0x0C..0x10].copy_from_slice(&45_000i32.to_le_bytes());
        assert!(is_valid_club_bgt_buf(&valid_poor, 1708));

        // Legitimate top club with tb = 20_395_280, tr = 15_000_000, wb = 1_560_737 must pass.
        let mut valid_top = [0u8; 0x14];
        valid_top[0x00..0x04].copy_from_slice(&1u32.to_le_bytes());
        valid_top[0x04..0x08].copy_from_slice(&20_395_280i32.to_le_bytes());
        valid_top[0x08..0x0C].copy_from_slice(&15_000_000i32.to_le_bytes());
        valid_top[0x0C..0x10].copy_from_slice(&1_560_737i32.to_le_bytes());
        assert!(is_valid_club_bgt_buf(&valid_top, 1708));

        // Bogus fin_ptr carrying a live pointer at +0x14 must be rejected.
        let mut bogus_fin = [0u8; 0x50];
        bogus_fin[0x14..0x1C].copy_from_slice(&0x0000_6FFF_D757_2000u64.to_le_bytes());
        assert!(!is_valid_club_fin_buf(&bogus_fin));

        // Club in debt (negative balance / negative transfer budget) with small wage budget must pass.
        let mut debt_fin = [0u8; 0x50];
        debt_fin[0x14..0x18].copy_from_slice(&(-125_000_000i32).to_le_bytes());
        assert!(is_valid_club_fin_buf(&debt_fin));
        let mut debt_bgt = [0u8; 0x14];
        debt_bgt[0x00..0x04].copy_from_slice(&0u32.to_le_bytes());
        debt_bgt[0x04..0x08].copy_from_slice(&(-5_000_000i32).to_le_bytes());
        debt_bgt[0x08..0x0C].copy_from_slice(&(-8_000_000i32).to_le_bytes());
        debt_bgt[0x0C..0x10].copy_from_slice(&15_000i32.to_le_bytes());
        assert!(is_valid_club_bgt_buf(&debt_bgt, 1708));
    }

    #[test]
    fn staff_disables_unverified_role_ptr_writes() {
        let schema = schema_for(GameVersion::Fm26);
        let base_ptr = 0x7000_2000_0000u64;
        let s = LiveEntityPtrs::Staff {
            uid: 9876,
            ptr: base_ptr,
        };
        assert_eq!(s.resolve("attributes.judging_ability", schema).unwrap().address, base_ptr + 0x02C);
        assert_eq!(s.resolve("attributes.goalkeeping_coaching", schema).unwrap().address, base_ptr + 0x02B);
        assert_eq!(s.resolve("attributes.defending_coaching", schema).unwrap().address, base_ptr + 0x033);
        assert_eq!(s.resolve("attributes.fitness_coaching", schema).unwrap().address, base_ptr + 0x034);
        assert_eq!(s.resolve("attributes.possession_coaching", schema).unwrap().address, base_ptr + 0x035);
        assert_eq!(s.resolve("attributes.technical_coaching", schema).unwrap().address, base_ptr + 0x036);
        assert_eq!(s.resolve("attributes.set_pieces_coaching", schema).unwrap().address, base_ptr + 0x043);
        assert_eq!(s.resolve("attributes.determination", schema).unwrap().address, base_ptr + 0x01D);
        assert_eq!(s.resolve("attributes.tactical_knowledge", schema).unwrap().address, base_ptr + 0x031);
        assert_eq!(s.resolve("attributes.data_analysis", schema).unwrap().address, base_ptr + 0x03C);
        assert_eq!(s.resolve("attributes.negotiating", schema).unwrap().address, base_ptr + 0x041);
        assert_eq!(s.resolve("attributes.judging_staff", schema).unwrap().address, base_ptr + 0x042);
        assert_eq!(s.resolve("attributes.physiotherapy", schema).unwrap().address, base_ptr + 0x030);
        assert_eq!(s.resolve("attributes.sports_science", schema).unwrap().address, base_ptr + 0x03F);
        assert_eq!(s.resolve("attributes.ca", schema).unwrap().address, base_ptr + 0x0DA);
        assert_eq!(s.resolve("attributes.adaptability", schema).unwrap().address, base_ptr + 0x170);
        assert_eq!(s.resolve("attributes.hidden.professionalism", schema).unwrap().address, base_ptr + 0x174);
        assert_eq!(s.resolve("attributes.hidden.controversy", schema).unwrap().address, base_ptr + 0x177);
        assert!(s.resolve("roles.manager", schema).is_none());
        assert!(s.resolve("roles.coach", schema).is_none());

        // Ensure zero duplicate offsets across staff schema.
        let mut seen = std::collections::HashSet::new();
        for &(name, off, _) in schema.staff_attr_offsets {
            assert!(seen.insert(off), "duplicate staff offset {off:#x} on {name}");
        }
    }
}
