//! Raw NTFS volume access: MFT enumeration and USN Journal delta reads via
//! `DeviceIoControl`.
//!
//! Requires an elevated token (Administrator) because the volume handle
//! `\\.\C:` is opened with `GENERIC_READ`.

#![cfg(windows)]

use std::ffi::c_void;
use std::fs::File;
use std::os::windows::io::{AsRawHandle, FromRawHandle};

use windows::Win32::Foundation::{
    ERROR_HANDLE_EOF, ERROR_JOURNAL_DELETE_IN_PROGRESS, ERROR_JOURNAL_ENTRY_DELETED,
    ERROR_JOURNAL_NOT_ACTIVE, HANDLE, INVALID_HANDLE_VALUE, WIN32_ERROR,
};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    OPEN_EXISTING,
};
use windows::Win32::System::IO::DeviceIoControl;
use windows::Win32::System::Ioctl::{
    FSCTL_CREATE_USN_JOURNAL, FSCTL_ENUM_USN_DATA, FSCTL_QUERY_USN_JOURNAL,
    FSCTL_READ_USN_JOURNAL,
};
use windows::core::PCWSTR;

use crate::win::{err_code, to_wide};

const GENERIC_READ: u32 = 0x8000_0000;

#[derive(Debug, Clone)]
pub struct UsnRecord {
    pub frn: u64,
    pub parent: u64,
    pub reason: u32,
    pub attrs: u32,
    pub name: Box<str>,
}

#[derive(Debug, Clone, Copy)]
pub struct JournalInfo {
    pub journal_id: u64,
    pub first_usn: i64,
    pub next_usn: i64,
}

#[repr(C)]
struct MftEnumData {
    start_frn: u64,
    low_usn: i64,
    high_usn: i64,
}

#[repr(C)]
struct ReadUsnJournalData {
    start_usn: i64,
    reason_mask: u32,
    return_only_on_close: u32,
    timeout: u64,
    bytes_to_wait_for: u64,
    journal_id: u64,
}

#[repr(C)]
struct CreateUsnJournalData {
    maximum_size: u64,
    allocation_delta: u64,
}

pub struct VolumeHandle {
    file: File,
}

fn device_io_control(
    handle: HANDLE,
    code: u32,
    input: &[u8],
    output: &mut [u8],
) -> Result<usize, WIN32_ERROR> {
    let mut returned = 0u32;
    let (in_ptr, in_len) = if input.is_empty() {
        (None, 0u32)
    } else {
        (Some(input.as_ptr() as *const c_void), input.len() as u32)
    };
    let out_ptr = if output.is_empty() {
        None
    } else {
        Some(output.as_mut_ptr() as *mut c_void)
    };
    let result = unsafe {
        DeviceIoControl(
            handle,
            code,
            in_ptr,
            in_len,
            out_ptr,
            output.len() as u32,
            Some(&mut returned),
            None,
        )
    };
    match result {
        Ok(()) => Ok(returned as usize),
        Err(e) => Err(WIN32_ERROR(err_code(&e))),
    }
}

fn is_err(code: WIN32_ERROR, expected: WIN32_ERROR) -> bool {
    code.0 == expected.0
}

impl VolumeHandle {
    pub fn open(drive: char) -> Result<Self, WIN32_ERROR> {
        let path = to_wide(&format!("\\\\.\\{}:", drive));
        let handle = unsafe {
            CreateFileW(
                PCWSTR(path.as_ptr()),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };
        match handle {
            Ok(h) if h.0 != INVALID_HANDLE_VALUE.0 && !h.0.is_null() => {
                let file = unsafe { File::from_raw_handle(h.0) };
                Ok(Self { file })
            }
            Ok(_) => Err(unsafe { windows::Win32::Foundation::GetLastError() }),
            Err(e) => Err(WIN32_ERROR(err_code(&e))),
        }
    }

    fn handle(&self) -> HANDLE {
        HANDLE(self.file.as_raw_handle() as *mut c_void)
    }

    /// Query the USN Journal. Fails with `ERROR_JOURNAL_NOT_ACTIVE` when the
    /// journal has not been created yet.
    pub fn query_journal(&self) -> Result<JournalInfo, WIN32_ERROR> {
        let mut out = [0u8; 128];
        let returned =
            device_io_control(self.handle(), FSCTL_QUERY_USN_JOURNAL, &[], &mut out)?;
        if returned < 56 {
            return Err(WIN32_ERROR(87)); // ERROR_INVALID_PARAMETER
        }
        Ok(JournalInfo {
            journal_id: u64::from_le_bytes(out[0..8].try_into().unwrap()),
            first_usn: i64::from_le_bytes(out[8..16].try_into().unwrap()),
            next_usn: i64::from_le_bytes(out[16..24].try_into().unwrap()),
        })
    }

    /// Create a USN Journal on the volume so MFT enumeration / change tracking
    /// can proceed.
    pub fn create_journal(&self) -> Result<(), WIN32_ERROR> {
        let input = CreateUsnJournalData {
            maximum_size: 64 * 1024 * 1024,
            allocation_delta: 8 * 1024 * 1024,
        };
        let bytes = unsafe {
            std::slice::from_raw_parts(
                &input as *const CreateUsnJournalData as *const u8,
                std::mem::size_of::<CreateUsnJournalData>(),
            )
        };
        let mut out = [0u8; 16];
        device_io_control(self.handle(), FSCTL_CREATE_USN_JOURNAL, bytes, &mut out).map(|_| ())
    }

    /// Enumerate every MFT record whose USN <= `high_usn` and feed it to
    /// `on_record`.
    pub fn enum_mft<F: FnMut(UsnRecord)>(
        &self,
        high_usn: i64,
        mut on_record: F,
    ) -> Result<(), WIN32_ERROR> {
        let handle = self.handle();
        let mut buffer = vec![0u8; 1024 * 1024];
        let mut start_frn = 0u64;
        loop {
            let input = MftEnumData {
                start_frn,
                low_usn: 0,
                high_usn,
            };
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    &input as *const MftEnumData as *const u8,
                    std::mem::size_of::<MftEnumData>(),
                )
            };
            match device_io_control(handle, FSCTL_ENUM_USN_DATA, bytes, &mut buffer) {
                Ok(returned) => {
                    if returned < 8 {
                        break;
                    }
                    let next = u64::from_le_bytes(buffer[0..8].try_into().unwrap());
                    let parsed = parse_usn_records(&buffer[8..returned], &mut |rec| {
                        on_record(rec);
                        true
                    });
                    if next == 0 || next == start_frn || parsed == 0 {
                        break;
                    }
                    start_frn = next;
                }
                Err(e) if is_err(e, ERROR_HANDLE_EOF) => break,
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// Read all USN Journal records after `start_usn`.
    ///
    /// Returns the new stable "next USN" cursor and the records in order. When
    /// the journal was deleted/recreated (`ERROR_JOURNAL_ENTRY_DELETED`, ...)
    /// the caller must re-enumerate the MFT from scratch.
    pub fn read_usn(
        &self,
        start_usn: i64,
        journal_id: u64,
    ) -> Result<(i64, Vec<UsnRecord>), WIN32_ERROR> {
        let handle = self.handle();
        let mut buffer = vec![0u8; 512 * 1024];
        let mut usn = start_usn;
        let mut records = Vec::new();
        loop {
            let input = ReadUsnJournalData {
                start_usn: usn,
                reason_mask: 0xFFFF_FFFF,
                return_only_on_close: 0,
                timeout: 0,
                bytes_to_wait_for: 0,
                journal_id,
            };
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    &input as *const ReadUsnJournalData as *const u8,
                    std::mem::size_of::<ReadUsnJournalData>(),
                )
            };
            match device_io_control(handle, FSCTL_READ_USN_JOURNAL, bytes, &mut buffer) {
                Ok(returned) => {
                    if returned < 8 {
                        return Ok((usn, records));
                    }
                    let next = i64::from_le_bytes(buffer[0..8].try_into().unwrap());
                    parse_usn_records(&buffer[8..returned], &mut |rec| {
                        records.push(rec);
                        true
                    });
                    if next == usn {
                        return Ok((usn, records));
                    }
                    usn = next;
                }
                Err(e) if is_err(e, ERROR_HANDLE_EOF) => return Ok((usn, records)),
                Err(e) => return Err(e),
            }
        }
    }
}

/// Parse back-to-back `USN_RECORD_V2` / `USN_RECORD_V3` entries from `data`.
/// Returns the number of records parsed. `f` may return `false` to stop.
fn parse_usn_records(data: &[u8], f: &mut impl FnMut(UsnRecord) -> bool) -> usize {
    let mut offset = 0usize;
    let mut count = 0usize;
    while offset + 8 <= data.len() {
        let rec_len =
            u32::from_le_bytes(data[offset..offset + 4].try_into().unwrap()) as usize;
        if rec_len < 60 || offset + rec_len > data.len() {
            break;
        }
        let rec = &data[offset..offset + rec_len];
        let major = u16::from_le_bytes([rec[4], rec[5]]);
        let parsed = match major {
            // USN_RECORD_V2: 64-bit FRNs.
            2 => parse_record_v2(rec),
            // USN_RECORD_V3: 128-bit FRNs (low 64 bits used as key; NTFS FRNs
            // fit in 64 bits and volumes are NTFS-only here).
            3 => parse_record_v3(rec),
            _ => None,
        };
        if let Some(record) = parsed {
            count += 1;
            if !f(record) {
                break;
            }
        }
        offset += rec_len;
    }
    count
}

fn parse_record_v2(rec: &[u8]) -> Option<UsnRecord> {
    if rec.len() < 60 {
        return None;
    }
    let frn = read_u64(rec, 8)?;
    let parent = read_u64(rec, 16)?;
    let reason = read_u32(rec, 40)?;
    let attrs = read_u32(rec, 52)?;
    let name_len = read_u16(rec, 56)? as usize;
    let name_off = read_u16(rec, 58)? as usize;
    decode_name(rec, frn, parent, reason, attrs, name_len, name_off)
}

fn parse_record_v3(rec: &[u8]) -> Option<UsnRecord> {
    if rec.len() < 76 {
        return None;
    }
    // FILE_ID_128 is 16 bytes; keep the low 64 bits (first 8 bytes, little endian).
    let frn = read_u64(rec, 8)?;
    let parent = read_u64(rec, 24)?;
    let reason = read_u32(rec, 56)?;
    let attrs = read_u32(rec, 68)?;
    let name_len = read_u16(rec, 72)? as usize;
    let name_off = read_u16(rec, 74)? as usize;
    decode_name(rec, frn, parent, reason, attrs, name_len, name_off)
}

fn decode_name(
    rec: &[u8],
    frn: u64,
    parent: u64,
    reason: u32,
    attrs: u32,
    name_len: usize,
    name_off: usize,
) -> Option<UsnRecord> {
    if name_len == 0 || name_len % 2 != 0 {
        return None;
    }
    let end = name_off.checked_add(name_len)?;
    if name_off < 8 || end > rec.len() {
        return None;
    }
    let raw = &rec[name_off..end];
    let units: Vec<u16> = raw
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let name = String::from_utf16_lossy(&units);
    if name.is_empty() {
        return None;
    }
    Some(UsnRecord {
        frn,
        parent,
        reason,
        attrs,
        name: name.into_boxed_str(),
    })
}

fn read_u16(rec: &[u8], off: usize) -> Option<u16> {
    Some(u16::from_le_bytes(rec.get(off..off + 2)?.try_into().ok()?))
}

fn read_u32(rec: &[u8], off: usize) -> Option<u32> {
    Some(u32::from_le_bytes(rec.get(off..off + 4)?.try_into().ok()?))
}

fn read_u64(rec: &[u8], off: usize) -> Option<u64> {
    Some(u64::from_le_bytes(rec.get(off..off + 8)?.try_into().ok()?))
}

/// Reasons used by the daemon.
pub fn is_journal_reset(code: WIN32_ERROR) -> bool {
    is_err(code, ERROR_JOURNAL_ENTRY_DELETED)
        || is_err(code, ERROR_JOURNAL_NOT_ACTIVE)
        || is_err(code, ERROR_JOURNAL_DELETE_IN_PROGRESS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_v2_record(frn: u64, parent: u64, reason: u32, attrs: u32, name: &str) -> Vec<u8> {
        let units: Vec<u16> = name.encode_utf16().collect();
        let name_off = 60usize;
        let name_len = units.len() * 2;
        let rec_len = (name_off + name_len + 7) & !7;
        let mut rec = vec![0u8; rec_len];
        rec[0..4].copy_from_slice(&(rec_len as u32).to_le_bytes());
        rec[4..6].copy_from_slice(&2u16.to_le_bytes());
        rec[6..8].copy_from_slice(&0u16.to_le_bytes());
        rec[8..16].copy_from_slice(&frn.to_le_bytes());
        rec[16..24].copy_from_slice(&parent.to_le_bytes());
        rec[40..44].copy_from_slice(&reason.to_le_bytes());
        rec[52..56].copy_from_slice(&attrs.to_le_bytes());
        rec[56..58].copy_from_slice(&(name_len as u16).to_le_bytes());
        rec[58..60].copy_from_slice(&(name_off as u16).to_le_bytes());
        for (i, u) in units.iter().enumerate() {
            rec[name_off + i * 2..name_off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        rec
    }

    #[test]
    fn parses_v2_records() {
        let mut data = Vec::new();
        data.extend_from_slice(&make_v2_record(42, 5, 0x100, 0x20, "hello.txt"));
        data.extend_from_slice(&make_v2_record(43, 5, 0x200, 0x10, "目錄"));
        let mut out = Vec::new();
        let count = parse_usn_records(&data, &mut |rec| {
            out.push(rec);
            true
        });
        assert_eq!(count, 2);
        assert_eq!(out[0].frn, 42);
        assert_eq!(out[0].parent, 5);
        assert_eq!(out[0].name.as_ref(), "hello.txt");
        assert_eq!(out[1].name.as_ref(), "目錄");
        assert_eq!(out[1].reason, 0x200);
    }

    #[test]
    fn parses_v3_records() {
        let units: Vec<u16> = "reparse".encode_utf16().collect();
        let name_off = 76usize;
        let name_len = units.len() * 2;
        let rec_len = (name_off + name_len + 7) & !7;
        let mut rec = vec![0u8; rec_len];
        rec[0..4].copy_from_slice(&(rec_len as u32).to_le_bytes());
        rec[4..6].copy_from_slice(&3u16.to_le_bytes());
        rec[8..16].copy_from_slice(&777u64.to_le_bytes());
        rec[24..32].copy_from_slice(&888u64.to_le_bytes());
        rec[56..60].copy_from_slice(&0x100u32.to_le_bytes());
        rec[68..72].copy_from_slice(&0x20u32.to_le_bytes());
        rec[72..74].copy_from_slice(&(name_len as u16).to_le_bytes());
        rec[74..76].copy_from_slice(&(name_off as u16).to_le_bytes());
        for (i, u) in units.iter().enumerate() {
            rec[name_off + i * 2..name_off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
        }
        let mut out = Vec::new();
        let count = parse_usn_records(&rec, &mut |r| {
            out.push(r);
            true
        });
        assert_eq!(count, 1);
        assert_eq!(out[0].frn, 777);
        assert_eq!(out[0].parent, 888);
        assert_eq!(out[0].name.as_ref(), "reparse");
    }
}
