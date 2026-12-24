//! Windows 檔案剪貼簿：OLE IDataObject 雙向支援。
//!
//! 複製出去同時提供 CF_HDROP（本機既有檔案）與
//! FileGroupDescriptorW/FileContents（虛擬檔案，RustDesk/AnyDesk/RDP 認這套）；
//! 貼上進來先讀 CF_HDROP，沒有或路徑不存在時改讀虛擬檔案串流落地。

use crate::models::{
    ClipboardInspection, ClipboardVirtualEntry, ClipboardWriteResult, ConflictInfo, Failure,
    OpResult,
};
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::mem::{size_of, ManuallyDrop};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc, Mutex, OnceLock};
use std::time::Instant;

use windows::core::{implement, Ref, BOOL, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    DV_E_DVASPECT, DV_E_FORMATETC, DV_E_LINDEX, DV_E_TYMED, E_FAIL, E_INVALIDARG, E_NOTIMPL,
    FILETIME, GlobalFree, HANDLE, HGLOBAL, OLE_E_ADVISENOTSUPPORTED, POINTL, SIZE, S_FALSE, S_OK,
    STG_E_INVALIDFUNCTION,
};
use windows::Win32::Storage::FileSystem::{
    GetFileInformationByHandle, SetFileAttributesW, SetFileTime, BY_HANDLE_FILE_INFORMATION,
    FILE_ATTRIBUTE_DIRECTORY, FILE_FLAGS_AND_ATTRIBUTES,
};
use windows::Win32::System::Com::{
    DATADIR_GET, DATADIR_SET, DVASPECT_CONTENT, FORMATETC, IAdviseSink, IDataObject,
    IDataObject_Impl, IEnumFORMATETC, IEnumFORMATETC_Impl, IEnumSTATDATA, ISequentialStream_Impl,
    IStream, IStream_Impl, LOCKTYPE, STATFLAG, STATSTG, STGC, STGMEDIUM, STGMEDIUM_0,
    STREAM_SEEK, STREAM_SEEK_CUR, STREAM_SEEK_END, STREAM_SEEK_SET, TYMED_FILE, TYMED_HGLOBAL,
    TYMED_ISTREAM,
};
use windows::Win32::System::DataExchange::{GetClipboardSequenceNumber, RegisterClipboardFormatW};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::System::Ole::{
    OleFlushClipboard, OleGetClipboard, OleInitialize, OleSetClipboard, OleUninitialize,
    ReleaseStgMedium, CF_HDROP, DROPEFFECT_COPY, DROPEFFECT_LINK, DROPEFFECT_MOVE,
};
use windows::Win32::UI::Shell::{
    CFSTR_FILECONTENTS, CFSTR_FILEDESCRIPTORW, CFSTR_FILENAMEW, CFSTR_PERFORMEDDROPEFFECT,
    CFSTR_PREFERREDDROPEFFECT, DROPFILES, FD_ACCESSTIME, FD_ATTRIBUTES, FD_CREATETIME,
    FD_FILESIZE, FD_WRITESTIME, FILEDESCRIPTORW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_QUIT,
};

const MAX_ENTRIES: usize = 100_000;
const CHUNK: usize = 256 * 1024;

#[derive(Clone, Copy)]
struct Formats {
    descriptor: u16,
    contents: u16,
    preferred_effect: u16,
    performed_effect: u16,
    logical_performed_effect: u16,
    paste_succeeded: u16,
    file_name_w: u16,
}

fn register(name: PCWSTR) -> u16 {
    unsafe { RegisterClipboardFormatW(name) as u16 }
}

fn formats() -> Formats {
    static FORMATS: OnceLock<Formats> = OnceLock::new();
    *FORMATS.get_or_init(|| Formats {
        descriptor: register(CFSTR_FILEDESCRIPTORW),
        contents: register(CFSTR_FILECONTENTS),
        preferred_effect: register(CFSTR_PREFERREDDROPEFFECT),
        performed_effect: register(CFSTR_PERFORMEDDROPEFFECT),
        logical_performed_effect: register(windows::core::w!("Logical Performed DropEffect")),
        paste_succeeded: register(windows::core::w!("Paste Succeeded")),
        file_name_w: register(CFSTR_FILENAMEW),
    })
}

fn wide_os(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

/// OLE 初始化守衛：同一執行緒重複初始化回 S_FALSE 也要配對 OleUninitialize；
/// 若該執行緒已是 MTA（RPC_E_CHANGED_MODE），不強制改 apartment，COM 仍可跨 apartment 呼叫。
struct OleGuard {
    uninitialize: bool,
}

impl OleGuard {
    fn new() -> Self {
        let hr = unsafe { OleInitialize(None) };
        Self {
            uninitialize: hr.is_ok(),
        }
    }
}

impl Drop for OleGuard {
    fn drop(&mut self) {
        if self.uninitialize {
            unsafe { OleUninitialize() };
        }
    }
}

fn alloc_hglobal(bytes: &[u8]) -> windows::core::Result<HGLOBAL> {
    unsafe {
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len().max(1))?;
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            let _ = GlobalFree(Some(handle));
            return Err(E_FAIL.into());
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr as *mut u8, bytes.len());
        let _ = GlobalUnlock(handle);
        Ok(handle)
    }
}

fn hglobal_medium(bytes: &[u8]) -> windows::core::Result<STGMEDIUM> {
    Ok(STGMEDIUM {
        tymed: TYMED_HGLOBAL.0 as u32,
        u: STGMEDIUM_0 {
            hGlobal: alloc_hglobal(bytes)?,
        },
        pUnkForRelease: ManuallyDrop::new(None),
    })
}

fn read_hglobal(handle: HGLOBAL) -> Result<Vec<u8>, String> {
    unsafe {
        let size = GlobalSize(handle);
        if size == 0 {
            return Err("clipboard HGLOBAL is empty".into());
        }
        let ptr = GlobalLock(handle);
        if ptr.is_null() {
            return Err("GlobalLock failed".into());
        }
        let bytes = std::slice::from_raw_parts(ptr as *const u8, size).to_vec();
        let _ = GlobalUnlock(handle);
        Ok(bytes)
    }
}

fn format_etc(cf: u16, tymed: u32, lindex: i32) -> FORMATETC {
    FORMATETC {
        cfFormat: cf,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex,
        tymed,
    }
}

/// 讀取 IDataObject 的 HGLOBAL 格式；格式不存在回 Ok(None)。
fn get_hglobal_format(object: &IDataObject, cf: u16) -> Result<Option<Vec<u8>>, String> {
    if cf == 0 {
        return Ok(None);
    }
    let fmt = format_etc(cf, TYMED_HGLOBAL.0 as u32, -1);
    if unsafe { object.QueryGetData(&fmt) } != S_OK {
        return Ok(None);
    }
    let mut medium = unsafe { object.GetData(&fmt) }
        .map_err(|e| format!("IDataObject::GetData(format {cf}): {}", e.message()))?;
    let result = if medium.tymed == TYMED_HGLOBAL.0 as u32 {
        read_hglobal(unsafe { medium.u.hGlobal }).map(Some)
    } else {
        Err(format!("unexpected tymed {} for format {cf}", medium.tymed))
    };
    unsafe { ReleaseStgMedium(&mut medium) };
    result
}

fn get_dword_format(object: &IDataObject, cf: u16) -> Option<u32> {
    let bytes = get_hglobal_format(object, cf).ok()??;
    if bytes.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes(bytes[..4].try_into().ok()?))
}

fn parse_hdrop(bytes: &[u8]) -> Vec<String> {
    if bytes.len() < size_of::<DROPFILES>() {
        return Vec::new();
    }
    let header = unsafe { std::ptr::read_unaligned(bytes.as_ptr() as *const DROPFILES) };
    let offset = header.pFiles as usize;
    if offset >= bytes.len() {
        return Vec::new();
    }
    let mut paths = Vec::new();
    if header.fWide.as_bool() {
        let units: Vec<u16> = bytes[offset..]
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        for part in units.split(|u| *u == 0) {
            if part.is_empty() {
                break;
            }
            paths.push(String::from_utf16_lossy(part));
        }
    } else {
        for part in bytes[offset..].split(|b| *b == 0) {
            if part.is_empty() {
                break;
            }
            paths.push(String::from_utf8_lossy(part).into_owned());
        }
    }
    paths
}

fn build_hdrop(paths: &[String]) -> Vec<u8> {
    let header = size_of::<DROPFILES>();
    let mut units: Vec<u16> = Vec::new();
    for path in paths {
        units.extend(OsStr::new(path).encode_wide());
        units.push(0);
    }
    units.push(0);
    let mut bytes = vec![0u8; header + units.len() * 2];
    let df = DROPFILES {
        pFiles: header as u32,
        pt: Default::default(),
        fNC: BOOL(0),
        fWide: BOOL(1),
    };
    unsafe {
        std::ptr::write_unaligned(bytes.as_mut_ptr() as *mut DROPFILES, df);
        std::ptr::copy_nonoverlapping(
            units.as_ptr() as *const u8,
            bytes.as_mut_ptr().add(header),
            units.len() * 2,
        );
    }
    bytes
}

#[derive(Clone)]
struct CopyEntry {
    source: PathBuf,
    relative: String,
    is_dir: bool,
    size: u64,
    attributes: u32,
    creation: FILETIME,
    access: FILETIME,
    write: FILETIME,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct FileIdentity {
    volume: u32,
    index: u64,
}

fn file_identity(path: &Path) -> Option<FileIdentity> {
    let file = OpenOptions::new().read(true).open(path).ok().or_else(|| {
        // 目錄需要 FILE_FLAG_BACKUP_SEMANTICS 才能開 handle；用 metadata 路徑退回 None，
        // 刪除保護會改以「路徑仍存在且為目錄」判斷（見 delete_cut_sources）。
        None
    })?;
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    unsafe {
        GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info).ok()?;
    }
    Some(FileIdentity {
        volume: info.dwVolumeSerialNumber,
        index: ((info.nFileIndexHigh as u64) << 32) | info.nFileIndexLow as u64,
    })
}

fn filetime_from_metadata(meta: &fs::Metadata, which: u8) -> FILETIME {
    // MetadataExt 的 creation_time/last_access_time/last_write_time 已是 FILETIME ticks
    let ticks = match which {
        0 => meta.creation_time(),
        1 => meta.last_access_time(),
        _ => meta.last_write_time(),
    };
    FILETIME {
        dwLowDateTime: (ticks & 0xffff_ffff) as u32,
        dwHighDateTime: (ticks >> 32) as u32,
    }
}

fn collect_entries(top_paths: &[String]) -> Result<(Vec<CopyEntry>, Option<String>), String> {
    let mut entries: Vec<CopyEntry> = Vec::new();
    let mut warning: Option<String> = None;
    for top in top_paths {
        let top_path = PathBuf::from(top);
        let Some(name) = top_path.file_name() else {
            return Err(format!("invalid path: {top}"));
        };
        collect_one(&top_path, &name.to_string_lossy(), &mut entries, &mut warning)?;
        if entries.len() > MAX_ENTRIES {
            warning = Some(format!(
                "too many files ({}) for virtual-file clipboard; only CF_HDROP is available",
                entries.len()
            ));
            break;
        }
    }
    if entries
        .iter()
        .any(|e| e.relative.encode_utf16().count() > 259)
    {
        warning = Some(
            "a relative path exceeds 259 characters; only CF_HDROP is available".into(),
        );
    }
    Ok((entries, warning))
}

fn collect_one(
    path: &Path,
    relative: &str,
    entries: &mut Vec<CopyEntry>,
    warning: &mut Option<String>,
) -> Result<(), String> {
    if entries.len() > MAX_ENTRIES {
        return Ok(());
    }
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let is_symlink = meta.file_type().is_symlink();
    // symlink 在虛擬檔案格式無法表達；以目標內容呈現（CF_HDROP 仍保留原路徑）
    let effective = if is_symlink {
        fs::metadata(path).unwrap_or_else(|_| meta.clone())
    } else {
        meta.clone()
    };
    let is_dir = effective.is_dir();
    entries.push(CopyEntry {
        source: path.to_path_buf(),
        relative: relative.to_string(),
        is_dir,
        size: if is_dir { 0 } else { effective.len() },
        attributes: effective.file_attributes(),
        creation: filetime_from_metadata(&effective, 0),
        access: filetime_from_metadata(&effective, 1),
        write: filetime_from_metadata(&effective, 2),
    });
    if is_dir && !is_symlink {
        let mut children: Vec<_> = fs::read_dir(path)
            .map_err(|e| format!("cannot list {}: {e}", path.display()))?
            .flatten()
            .collect();
        children.sort_by_key(|c| c.file_name());
        for child in children {
            let child_rel = format!("{relative}\\{}", child.file_name().to_string_lossy());
            if let Err(err) = collect_one(&child.path(), &child_rel, entries, warning) {
                // 單一子項目讀不到不應讓整個複製失敗；記 warning 並略過
                if warning.is_none() {
                    *warning = Some(err);
                }
            }
            if entries.len() > MAX_ENTRIES {
                break;
            }
        }
    }
    Ok(())
}

fn build_descriptor(entries: &[CopyEntry]) -> Vec<u8> {
    let item_size = size_of::<FILEDESCRIPTORW>();
    let mut bytes = vec![0u8; 4 + entries.len() * item_size];
    bytes[..4].copy_from_slice(&(entries.len() as u32).to_le_bytes());
    for (i, entry) in entries.iter().enumerate() {
        let mut desc = FILEDESCRIPTORW {
            dwFlags: (FD_ATTRIBUTES.0 | FD_CREATETIME.0 | FD_ACCESSTIME.0 | FD_WRITESTIME.0
                | FD_FILESIZE.0) as u32,
            clsid: Default::default(),
            sizel: SIZE::default(),
            pointl: POINTL::default(),
            dwFileAttributes: entry.attributes
                | if entry.is_dir {
                    FILE_ATTRIBUTE_DIRECTORY.0
                } else {
                    0
                },
            ftCreationTime: entry.creation,
            ftLastAccessTime: entry.access,
            ftLastWriteTime: entry.write,
            nFileSizeHigh: (entry.size >> 32) as u32,
            nFileSizeLow: (entry.size & 0xffff_ffff) as u32,
            cFileName: [0; 260],
        };
        let mut name_units = [0u16; 260];
        for (dst, src) in name_units
            .iter_mut()
            .zip(entry.relative.encode_utf16())
        {
            *dst = src;
        }
        desc.cFileName = name_units;
        unsafe {
            std::ptr::write_unaligned(
                bytes.as_mut_ptr().add(4 + i * item_size) as *mut FILEDESCRIPTORW,
                desc,
            );
        }
    }
    bytes
}

#[derive(Clone)]
struct VirtualEntry {
    raw_name: String,
    relative: PathBuf,
    is_dir: bool,
    size: Option<u64>,
    attributes: u32,
    last_write: Option<FILETIME>,
}

fn parse_descriptor(bytes: &[u8]) -> Result<Vec<VirtualEntry>, String> {
    if bytes.len() < 4 {
        return Err("FileGroupDescriptorW is truncated".into());
    }
    let count = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
    if count > MAX_ENTRIES {
        return Err(format!("too many virtual files: {count}"));
    }
    let item_size = size_of::<FILEDESCRIPTORW>();
    let needed = 4usize
        .checked_add(count.checked_mul(item_size).ok_or("descriptor size overflow")?)
        .ok_or("descriptor size overflow")?;
    if bytes.len() < needed {
        return Err(format!(
            "FileGroupDescriptorW truncated: {} bytes for {count} items",
            bytes.len()
        ));
    }
    let mut entries = Vec::with_capacity(count);
    for i in 0..count {
        let desc = unsafe {
            std::ptr::read_unaligned(
                bytes.as_ptr().add(4 + i * item_size) as *const FILEDESCRIPTORW
            )
        };
        let raw_name_units = desc.cFileName;
        let name_units: Vec<u16> = raw_name_units
            .iter()
            .take_while(|u| **u != 0)
            .copied()
            .collect();
        if name_units.is_empty() {
            return Err(format!("virtual file #{i} has an empty name"));
        }
        let raw_name = String::from_utf16_lossy(&name_units);
        let relative = crate::commands::clipboard::sanitize_relative_path(&raw_name)
            .map_err(|e| format!("virtual file {raw_name:?}: {e}"))?;
        let attributes = desc.dwFileAttributes;
        let is_dir = attributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        let size = if desc.dwFlags & FD_FILESIZE.0 as u32 != 0 {
            Some(((desc.nFileSizeHigh as u64) << 32) | desc.nFileSizeLow as u64)
        } else {
            None
        };
        let last_write = if desc.dwFlags & FD_WRITESTIME.0 as u32 != 0 {
            Some(desc.ftLastWriteTime)
        } else {
            None
        };
        entries.push(VirtualEntry {
            raw_name,
            relative,
            is_dir,
            size,
            attributes,
            last_write,
        });
    }
    Ok(entries)
}

fn read_virtual_entries(object: &IDataObject) -> Result<Option<Vec<VirtualEntry>>, String> {
    let fmt = formats();
    match get_hglobal_format(object, fmt.descriptor)? {
        Some(bytes) => Ok(Some(parse_descriptor(&bytes)?)),
        None => Ok(None),
    }
}

// ---------- FileContents 串流（延遲開啟檔案，不整檔載入） ----------

#[implement(IStream)]
struct FileStream {
    path: PathBuf,
    size: u64,
    file: Mutex<Option<File>>,
    pos: Mutex<u64>,
}

impl FileStream {
    fn new(path: PathBuf, size: u64) -> Self {
        Self {
            path,
            size,
            file: Mutex::new(None),
            pos: Mutex::new(0),
        }
    }

    fn ensure_open(&self) -> windows::core::Result<()> {
        let mut guard = self.file.lock().unwrap();
        if guard.is_none() {
            let mut file = File::open(&self.path).map_err(|_| windows::core::Error::from(E_FAIL))?;
            let pos = *self.pos.lock().unwrap();
            if pos > 0 {
                file.seek(SeekFrom::Start(pos))
                    .map_err(|_| windows::core::Error::from(E_FAIL))?;
            }
            *guard = Some(file);
        }
        Ok(())
    }
}

impl ISequentialStream_Impl for FileStream_Impl {
    fn Read(&self, pv: *mut core::ffi::c_void, cb: u32, pcbread: *mut u32) -> HRESULT {
        if pv.is_null() {
            return E_INVALIDARG;
        }
        if self.ensure_open().is_err() {
            return E_FAIL;
        }
        let mut guard = self.file.lock().unwrap();
        let Some(file) = guard.as_mut() else {
            return E_FAIL;
        };
        let buf = unsafe { std::slice::from_raw_parts_mut(pv as *mut u8, cb as usize) };
        match file.read(buf) {
            Ok(n) => {
                *self.pos.lock().unwrap() += n as u64;
                if !pcbread.is_null() {
                    unsafe { *pcbread = n as u32 };
                }
                if n == 0 && cb > 0 {
                    S_FALSE
                } else {
                    S_OK
                }
            }
            Err(_) => E_FAIL,
        }
    }

    fn Write(&self, _pv: *const core::ffi::c_void, _cb: u32, _pcbwritten: *mut u32) -> HRESULT {
        // 唯讀串流
        HRESULT(0x80070005_u32 as i32) // E_ACCESSDENIED
    }
}

impl IStream_Impl for FileStream_Impl {
    fn Seek(&self, dlibmove: i64, dworigin: STREAM_SEEK, plibnewposition: *mut u64) -> windows::core::Result<()> {
        let base: i128 = match dworigin {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => *self.pos.lock().unwrap() as i128,
            STREAM_SEEK_END => self.size as i128,
            _ => return Err(E_INVALIDARG.into()),
        };
        let target = base + dlibmove as i128;
        if target < 0 {
            return Err(E_INVALIDARG.into());
        }
        let target = target as u64;
        if let Some(file) = self.file.lock().unwrap().as_mut() {
            file.seek(SeekFrom::Start(target))
                .map_err(|_| windows::core::Error::from(E_FAIL))?;
        }
        *self.pos.lock().unwrap() = target;
        if !plibnewposition.is_null() {
            unsafe { *plibnewposition = target };
        }
        Ok(())
    }

    fn SetSize(&self, _libnewsize: u64) -> windows::core::Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn CopyTo(
        &self,
        pstm: Ref<IStream>,
        cb: u64,
        pcbread: *mut u64,
        pcbwritten: *mut u64,
    ) -> windows::core::Result<()> {
        let Some(target) = pstm.as_ref() else {
            return Err(E_INVALIDARG.into());
        };
        let mut remaining = cb;
        let mut total_read = 0u64;
        let mut total_written = 0u64;
        let mut buf = vec![0u8; CHUNK];
        while remaining > 0 {
            let want = remaining.min(CHUNK as u64) as u32;
            let mut read = 0u32;
            let hr = ISequentialStream_Impl::Read(
                self,
                buf.as_mut_ptr() as *mut core::ffi::c_void,
                want,
                &mut read,
            );
            if hr.is_err() {
                return Err(hr.into());
            }
            if read == 0 {
                break;
            }
            total_read += read as u64;
            let mut written = 0u32;
            let hr = unsafe {
                target.Write(buf.as_ptr() as *const core::ffi::c_void, read, Some(&mut written))
            };
            if hr.is_err() {
                return Err(hr.into());
            }
            total_written += written as u64;
            if written < read {
                break;
            }
            remaining -= read as u64;
        }
        if !pcbread.is_null() {
            unsafe { *pcbread = total_read };
        }
        if !pcbwritten.is_null() {
            unsafe { *pcbwritten = total_written };
        }
        Ok(())
    }

    fn Commit(&self, _grfcommitflags: &STGC) -> windows::core::Result<()> {
        Ok(())
    }

    fn Revert(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn LockRegion(&self, _liboffset: u64, _cb: u64, _dwlocktype: &LOCKTYPE) -> windows::core::Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn UnlockRegion(&self, _liboffset: u64, _cb: u64, _dwlocktype: u32) -> windows::core::Result<()> {
        Err(STG_E_INVALIDFUNCTION.into())
    }

    fn Stat(&self, pstatstg: *mut STATSTG, _grfstatflag: &STATFLAG) -> windows::core::Result<()> {
        if pstatstg.is_null() {
            return Err(E_INVALIDARG.into());
        }
        unsafe {
            *pstatstg = STATSTG {
                pwcsName: PWSTR::null(),
                r#type: 2, // STGTY_STREAM
                cbSize: self.size,
                ..Default::default()
            };
        }
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IStream> {
        let clone = FileStream::new(self.path.clone(), self.size);
        *clone.pos.lock().unwrap() = *self.pos.lock().unwrap();
        Ok(clone.into())
    }
}

// ---------- IEnumFORMATETC ----------

#[implement(IEnumFORMATETC)]
struct FormatEnumerator {
    formats: Vec<FORMATETC>,
    index: Mutex<usize>,
}

impl IEnumFORMATETC_Impl for FormatEnumerator_Impl {
    fn Next(&self, celt: u32, rgelt: *mut FORMATETC, pceltfetched: *mut u32) -> HRESULT {
        if rgelt.is_null() {
            return E_INVALIDARG;
        }
        let mut index = self.index.lock().unwrap();
        let mut fetched = 0u32;
        while fetched < celt && *index < self.formats.len() {
            unsafe { *rgelt.add(fetched as usize) = self.formats[*index] };
            *index += 1;
            fetched += 1;
        }
        if !pceltfetched.is_null() {
            unsafe { *pceltfetched = fetched };
        }
        if fetched == celt {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, celt: u32) -> windows::core::Result<()> {
        let mut index = self.index.lock().unwrap();
        let next = (*index).saturating_add(celt as usize);
        if next > self.formats.len() {
            *index = self.formats.len();
            return Err(S_FALSE.into());
        }
        *index = next;
        Ok(())
    }

    fn Reset(&self) -> windows::core::Result<()> {
        *self.index.lock().unwrap() = 0;
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumFORMATETC> {
        Ok(FormatEnumerator {
            formats: self.formats.clone(),
            index: Mutex::new(*self.index.lock().unwrap()),
        }
        .into())
    }
}

// ---------- IDataObject（複製出去） ----------

struct CutSource {
    path: PathBuf,
    identity: Option<FileIdentity>,
    is_dir: bool,
}

#[implement(IDataObject)]
struct FileDataObject {
    top_paths: Vec<String>,
    entries: Arc<Vec<CopyEntry>>,
    virtual_available: bool,
    /// 測試用：只提供虛擬檔案格式，模擬 RustDesk/AnyDesk 來源
    virtual_only: bool,
    cut: bool,
    cut_sources: Vec<CutSource>,
    delete_started: AtomicBool,
}

impl FileDataObject {
    fn offered_formats(&self, direction: u32) -> Vec<FORMATETC> {
        let fmt = formats();
        if direction == DATADIR_SET.0 as u32 {
            return vec![
                format_etc(fmt.performed_effect, TYMED_HGLOBAL.0 as u32, -1),
                format_etc(fmt.logical_performed_effect, TYMED_HGLOBAL.0 as u32, -1),
                format_etc(fmt.paste_succeeded, TYMED_HGLOBAL.0 as u32, -1),
            ];
        }
        let mut list = vec![format_etc(
            fmt.preferred_effect,
            TYMED_HGLOBAL.0 as u32,
            -1,
        )];
        if !self.virtual_only {
            list.push(format_etc(CF_HDROP.0, TYMED_HGLOBAL.0 as u32, -1));
            list.push(format_etc(fmt.file_name_w, TYMED_HGLOBAL.0 as u32, -1));
        }
        if self.virtual_available {
            list.push(format_etc(fmt.descriptor, TYMED_HGLOBAL.0 as u32, -1));
            list.push(format_etc(
                fmt.contents,
                (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0) as u32,
                -1,
            ));
        }
        list
    }

    fn validate(&self, requested: &FORMATETC) -> HRESULT {
        if requested.dwAspect != DVASPECT_CONTENT.0 {
            return DV_E_DVASPECT;
        }
        let fmt = formats();
        let hglobal = TYMED_HGLOBAL.0 as u32;
        match requested.cfFormat {
            cf if cf == fmt.preferred_effect
                || (!self.virtual_only && (cf == CF_HDROP.0 || cf == fmt.file_name_w)) =>
            {
                if requested.tymed & hglobal == 0 {
                    DV_E_TYMED
                } else if requested.lindex != -1 {
                    DV_E_LINDEX
                } else {
                    S_OK
                }
            }
            cf if cf == fmt.descriptor => {
                if !self.virtual_available {
                    DV_E_FORMATETC
                } else if requested.tymed & hglobal == 0 {
                    DV_E_TYMED
                } else if requested.lindex != -1 {
                    DV_E_LINDEX
                } else {
                    S_OK
                }
            }
            cf if cf == fmt.contents => {
                if !self.virtual_available {
                    return DV_E_FORMATETC;
                }
                if requested.tymed & (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0) as u32 == 0 {
                    return DV_E_TYMED;
                }
                // lindex=-1 只用於「是否支援此格式」的探測（遠端工具常用），GetData 仍要求確切索引
                if requested.lindex == -1 {
                    return S_OK;
                }
                match self.entries.get(requested.lindex as usize) {
                    Some(entry) if !entry.is_dir => S_OK,
                    _ => DV_E_LINDEX,
                }
            }
            _ => DV_E_FORMATETC,
        }
    }

    fn maybe_delete_cut_sources(&self, effect: u32) {
        if !self.cut || effect & DROPEFFECT_MOVE.0 == 0 {
            return;
        }
        if self.delete_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let sources: Vec<(PathBuf, Option<FileIdentity>, bool)> = self
            .cut_sources
            .iter()
            .map(|s| (s.path.clone(), s.identity, s.is_dir))
            .collect();
        // 刪除可能很久，不要堵住剪貼簿 STA 執行緒的訊息迴圈
        std::thread::spawn(move || {
            for (path, identity, is_dir) in sources {
                // 目標若已用 CF_HDROP 自行搬走，路徑不存在或已被新檔案占用：
                // 身分不符就不刪，避免刪錯同名新檔案。
                if let Some(expected) = identity {
                    if file_identity(&path) != Some(expected) {
                        continue;
                    }
                } else if !path.exists() {
                    continue;
                }
                let _ = if is_dir {
                    fs::remove_dir_all(&path)
                } else {
                    fs::remove_file(&path)
                };
            }
        });
    }
}

impl IDataObject_Impl for FileDataObject_Impl {
    fn GetData(&self, pformatetcin: *const FORMATETC) -> windows::core::Result<STGMEDIUM> {
        if pformatetcin.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let requested = unsafe { *pformatetcin };
        let hr = self.validate(&requested);
        if hr != S_OK {
            return Err(hr.into());
        }
        let fmt = formats();
        match requested.cfFormat {
            cf if cf == CF_HDROP.0 => hglobal_medium(&build_hdrop(&self.top_paths)),
            cf if cf == fmt.preferred_effect => {
                let effect = if self.cut {
                    DROPEFFECT_MOVE.0
                } else {
                    DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0
                };
                hglobal_medium(&effect.to_le_bytes())
            }
            cf if cf == fmt.file_name_w => {
                let first = self.top_paths.first().cloned().unwrap_or_default();
                let units = wide_os(OsStr::new(&first));
                let bytes: Vec<u8> = units.iter().flat_map(|u| u.to_le_bytes()).collect();
                hglobal_medium(&bytes)
            }
            cf if cf == fmt.descriptor => hglobal_medium(&build_descriptor(&self.entries)),
            cf if cf == fmt.contents => {
                if requested.lindex < 0 {
                    return Err(DV_E_LINDEX.into());
                }
                let entry = self
                    .entries
                    .get(requested.lindex as usize)
                    .filter(|e| !e.is_dir)
                    .ok_or_else(|| windows::core::Error::from(DV_E_LINDEX))?;
                if requested.tymed & TYMED_ISTREAM.0 as u32 != 0 {
                    let stream: IStream =
                        FileStream::new(entry.source.clone(), entry.size).into();
                    Ok(STGMEDIUM {
                        tymed: TYMED_ISTREAM.0 as u32,
                        u: STGMEDIUM_0 {
                            pstm: ManuallyDrop::new(Some(stream)),
                        },
                        pUnkForRelease: ManuallyDrop::new(None),
                    })
                } else {
                    // 只認 HGLOBAL 的消費者：整檔讀入（大檔風險由消費者選擇此 tymed 承擔）
                    let bytes = fs::read(&entry.source)
                        .map_err(|_| windows::core::Error::from(E_FAIL))?;
                    hglobal_medium(&bytes)
                }
            }
            _ => Err(DV_E_FORMATETC.into()),
        }
    }

    fn GetDataHere(
        &self,
        _pformatetc: *const FORMATETC,
        _pmedium: *mut STGMEDIUM,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn QueryGetData(&self, pformatetc: *const FORMATETC) -> HRESULT {
        if pformatetc.is_null() {
            return E_INVALIDARG;
        }
        self.validate(unsafe { &*pformatetc })
    }

    fn GetCanonicalFormatEtc(
        &self,
        _pformatectin: *const FORMATETC,
        pformatetcout: *mut FORMATETC,
    ) -> HRESULT {
        if !pformatetcout.is_null() {
            unsafe {
                (*pformatetcout).ptd = std::ptr::null_mut();
            }
        }
        E_NOTIMPL
    }

    fn SetData(
        &self,
        pformatetc: *const FORMATETC,
        pmedium: *const STGMEDIUM,
        frelease: BOOL,
    ) -> windows::core::Result<()> {
        if pformatetc.is_null() || pmedium.is_null() {
            return Err(E_INVALIDARG.into());
        }
        let requested = unsafe { *pformatetc };
        let fmt = formats();
        let accepted = requested.cfFormat == fmt.performed_effect
            || requested.cfFormat == fmt.logical_performed_effect
            || requested.cfFormat == fmt.paste_succeeded;
        if !accepted {
            // 未接受的格式不取走 medium 所有權，呼叫端自行釋放
            return Err(DV_E_FORMATETC.into());
        }
        let medium = unsafe { &*pmedium };
        let effect = if medium.tymed == TYMED_HGLOBAL.0 as u32 {
            read_hglobal(unsafe { medium.u.hGlobal })
                .ok()
                .filter(|b| b.len() >= 4)
                .map(|b| u32::from_le_bytes(b[..4].try_into().unwrap()))
        } else {
            None
        };
        if frelease.as_bool() {
            let mut owned = unsafe { std::ptr::read(pmedium) };
            unsafe { ReleaseStgMedium(&mut owned) };
        }
        if let Some(effect) = effect {
            self.maybe_delete_cut_sources(effect);
        }
        Ok(())
    }

    fn EnumFormatEtc(&self, dwdirection: u32) -> windows::core::Result<IEnumFORMATETC> {
        if dwdirection != DATADIR_GET.0 as u32 && dwdirection != DATADIR_SET.0 as u32 {
            return Err(E_INVALIDARG.into());
        }
        Ok(FormatEnumerator {
            formats: self.offered_formats(dwdirection),
            index: Mutex::new(0),
        }
        .into())
    }

    fn DAdvise(
        &self,
        _pformatetc: *const FORMATETC,
        _advf: u32,
        _padvsink: Ref<IAdviseSink>,
    ) -> windows::core::Result<u32> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn DUnadvise(&self, _dwconnection: u32) -> windows::core::Result<()> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }

    fn EnumDAdvise(&self) -> windows::core::Result<IEnumSTATDATA> {
        Err(OLE_E_ADVISENOTSUPPORTED.into())
    }
}

// ---------- 剪貼簿持有者 STA 執行緒 ----------
// OleSetClipboard 的 data object 由建立它的 apartment 服務外部呼叫，
// 該執行緒必須存活並泵訊息，否則遠端工具讀 FileContents 會卡死/失敗。

/// 我們的 IDataObject 內部狀態皆為 Arc/Mutex/Atomic，可安全跨執行緒；
/// windows crate 的介面型別本身未標 Send，這裡明確包裝。
struct SendDataObject(IDataObject);
unsafe impl Send for SendDataObject {}

enum OwnerRequest {
    Write {
        object: SendDataObject,
        response: mpsc::Sender<Result<(), String>>,
    },
    Flush {
        response: mpsc::Sender<Result<(), String>>,
    },
}

fn owner_sender() -> mpsc::Sender<OwnerRequest> {
    let cell = OWNER_CELL.get_or_init(|| Mutex::new(None));
    let mut guard = cell.lock().unwrap();
    if let Some(sender) = guard.as_ref() {
        // 執行緒可能已因剪貼簿被覆蓋而結束；用 try 探測存活
        // （channel 斷開時 send 會失敗，呼叫端會重試一次）
        return sender.clone();
    }
    let (tx, rx) = mpsc::channel::<OwnerRequest>();
    std::thread::Builder::new()
        .name("filemgra-clipboard-owner".into())
        .spawn(move || owner_loop(rx))
        .expect("spawn clipboard owner thread");
    *guard = Some(tx.clone());
    tx
}

fn send_owner_request(make: impl Fn(mpsc::Sender<Result<(), String>>) -> OwnerRequest) -> Result<(), String> {
    for attempt in 0..2 {
        let (tx, rx) = mpsc::channel();
        let sender = owner_sender();
        match sender.send(make(tx)) {
            Ok(()) => {
                return rx
                    .recv_timeout(std::time::Duration::from_secs(10))
                    .map_err(|_| "clipboard owner thread did not respond".to_string())?;
            }
            Err(_) => {
                // 持有者執行緒已結束（剪貼簿被其他程式覆蓋）；清掉舊 sender 後重建
                clear_owner_sender();
                if attempt == 1 {
                    return Err("clipboard owner thread unavailable".into());
                }
            }
        }
    }
    Err("clipboard owner thread unavailable".into())
}

fn clear_owner_sender() {
    if let Some(cell) = OWNER_CELL.get() {
        *cell.lock().unwrap() = None;
    }
}

static OWNER_CELL: OnceLock<Mutex<Option<mpsc::Sender<OwnerRequest>>>> = OnceLock::new();

fn owner_loop(rx: mpsc::Receiver<OwnerRequest>) {
    let _ole = OleGuard::new();
    let mut current: Option<IDataObject> = None;
    let mut current_sequence: u32 = 0;
    loop {
        // 泵 COM/視窗訊息，讓外部程序的 GetData 呼叫能進來
        unsafe {
            let mut msg = MSG::default();
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    return;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        match rx.recv_timeout(std::time::Duration::from_millis(15)) {
            Ok(OwnerRequest::Write { object, response }) => {
                let object = object.0;
                // 剪貼簿可能被其他程式（遠端桌面監控、剪貼簿歷史）短暫開啟，
                // CLIPBRD_E_CANT_OPEN 時重試約 2 秒，期間持續泵訊息。
                let mut result = unsafe { OleSetClipboard(&object) }
                    .map_err(|e| format!("OleSetClipboard: {}", e.message()));
                for _ in 0..40 {
                    if result.is_ok() {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                    unsafe {
                        let mut msg = MSG::default();
                        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                            let _ = TranslateMessage(&msg);
                            DispatchMessageW(&msg);
                        }
                    }
                    result = unsafe { OleSetClipboard(&object) }
                        .map_err(|e| format!("OleSetClipboard: {}", e.message()));
                }
                if result.is_ok() {
                    current_sequence = unsafe { GetClipboardSequenceNumber() };
                    current = Some(object);
                }
                let _ = response.send(result);
            }
            Ok(OwnerRequest::Flush { response }) => {
                let result = if current.is_some() {
                    unsafe { OleFlushClipboard() }
                        .map_err(|e| format!("OleFlushClipboard: {}", e.message()))
                } else {
                    Ok(())
                };
                let _ = current.take();
                let _ = response.send(result);
                return;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if current.is_some()
                    && unsafe { GetClipboardSequenceNumber() } != current_sequence
                {
                    // 剪貼簿已被其他程式覆蓋，OLE 已釋放我們的物件；執行緒功成身退
                    return;
                }
                if current.is_none() {
                    // 尚未持有任何物件時短暫等待第一個請求，逾時就結束避免常駐
                    // （recv_timeout 已等 15ms；用計數器給約 5 秒寬限）
                    static IDLE: AtomicU64 = AtomicU64::new(0);
                    if IDLE.fetch_add(1, Ordering::Relaxed) > 333 {
                        IDLE.store(0, Ordering::Relaxed);
                        return;
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

pub fn flush() {
    let _ = send_owner_request(|response| OwnerRequest::Flush { response });
    clear_owner_sender();
}

// ---------- 複製出去 ----------

pub fn write(paths: &[String], cut: bool) -> Result<ClipboardWriteResult, String> {
    if paths.is_empty() {
        return Ok(ClipboardWriteResult {
            entry_count: 0,
            virtual_available: false,
            warning: None,
        });
    }
    let (entries, warning) = collect_entries(paths)?;
    let virtual_available = warning.is_none() && entries.len() <= MAX_ENTRIES;
    let cut_sources = if cut {
        paths
            .iter()
            .map(|p| {
                let path = PathBuf::from(p);
                CutSource {
                    is_dir: path.is_dir(),
                    identity: file_identity(&path),
                    path,
                }
            })
            .collect()
    } else {
        Vec::new()
    };
    let entry_count = entries.len();
    let object: IDataObject = FileDataObject {
        top_paths: paths.to_vec(),
        entries: Arc::new(entries),
        virtual_available,
        virtual_only: false,
        cut,
        cut_sources,
        delete_started: AtomicBool::new(false),
    }
    .into();
    send_owner_request(|response| OwnerRequest::Write {
        object: SendDataObject(object.clone()),
        response,
    })?;
    Ok(ClipboardWriteResult {
        entry_count,
        virtual_available,
        warning,
    })
}

// ---------- 讀取 / 檢查 ----------

fn clipboard_object() -> Result<IDataObject, String> {
    unsafe { OleGetClipboard() }.map_err(|e| format!("OleGetClipboard: {}", e.message()))
}

fn preferred_cut(object: &IDataObject) -> bool {
    get_dword_format(object, formats().preferred_effect)
        .map(|effect| effect & DROPEFFECT_MOVE.0 != 0)
        .unwrap_or(false)
}

pub fn read() -> Result<Option<(Vec<String>, bool)>, String> {
    let _ole = OleGuard::new();
    let object = clipboard_object()?;
    match get_hglobal_format(&object, CF_HDROP.0)? {
        Some(bytes) => {
            let paths = parse_hdrop(&bytes);
            if paths.is_empty() {
                Ok(None)
            } else {
                Ok(Some((paths, preferred_cut(&object))))
            }
        }
        None => Ok(None),
    }
}

pub fn inspect(dest_dir: Option<&Path>) -> Result<ClipboardInspection, String> {
    let _ole = OleGuard::new();
    let sequence = unsafe { GetClipboardSequenceNumber() };
    let object = clipboard_object()?;
    let cut = preferred_cut(&object);
    let fmt = formats();
    let has_hdrop = unsafe {
        object.QueryGetData(&format_etc(CF_HDROP.0, TYMED_HGLOBAL.0 as u32, -1)) == S_OK
    };
    let has_descriptor = unsafe {
        object.QueryGetData(&format_etc(fmt.descriptor, TYMED_HGLOBAL.0 as u32, -1)) == S_OK
    };
    let has_file_data = has_hdrop || has_descriptor;

    // 1) CF_HDROP 且路徑實際存在 → 本機路徑貼上（既有行為）
    if has_hdrop {
        if let Some(bytes) = get_hglobal_format(&object, CF_HDROP.0)? {
            let paths: Vec<String> = parse_hdrop(&bytes)
                .into_iter()
                .filter(|p| Path::new(p).exists())
                .collect();
            if !paths.is_empty() {
                return Ok(ClipboardInspection {
                    kind: "paths".into(),
                    paths,
                    cut,
                    entries: Vec::new(),
                    conflicts: Vec::new(),
                    sequence: Some(sequence),
                    total_bytes: 0,
                    has_file_data,
                });
            }
        }
    }

    // 2) 虛擬檔案（遠端桌面）→ 回報 descriptor 供前端確認衝突
    if has_descriptor {
        if let Some(entries) = read_virtual_entries(&object)? {
            if !entries.is_empty() {
                let total_bytes = entries.iter().filter_map(|e| e.size).sum();
                let conflicts = dest_dir
                    .map(|dest| virtual_conflicts(&entries, dest))
                    .unwrap_or_default();
                return Ok(ClipboardInspection {
                    kind: "virtual".into(),
                    paths: Vec::new(),
                    cut,
                    entries: entries
                        .iter()
                        .map(|e| ClipboardVirtualEntry {
                            name: e
                                .relative
                                .file_name()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| e.raw_name.clone()),
                            relative_path: e.relative.to_string_lossy().into_owned(),
                            is_dir: e.is_dir,
                            size: e.size,
                        })
                        .collect(),
                    conflicts,
                    sequence: Some(sequence),
                    total_bytes,
                    has_file_data,
                });
            }
        }
    }

    Ok(ClipboardInspection {
        kind: "none".into(),
        paths: Vec::new(),
        cut: false,
        entries: Vec::new(),
        conflicts: Vec::new(),
        sequence: Some(sequence),
        total_bytes: 0,
        has_file_data,
    })
}

fn root_names(entries: &[VirtualEntry]) -> Vec<(String, bool)> {
    let mut roots: Vec<(String, bool)> = Vec::new();
    let mut seen: HashMap<String, usize> = HashMap::new();
    for entry in entries {
        let Some(first) = entry.relative.components().next() else {
            continue;
        };
        let name = first.as_os_str().to_string_lossy().into_owned();
        let is_dir = entry.is_dir || entry.relative.components().count() > 1;
        match seen.get(&name) {
            Some(&idx) => {
                if is_dir {
                    roots[idx].1 = true;
                }
            }
            None => {
                seen.insert(name.clone(), roots.len());
                roots.push((name, is_dir));
            }
        }
    }
    roots
}

fn virtual_conflicts(entries: &[VirtualEntry], dest_dir: &Path) -> Vec<ConflictInfo> {
    root_names(entries)
        .into_iter()
        .filter_map(|(name, _)| {
            let dest = dest_dir.join(&name);
            fs::symlink_metadata(&dest).ok().map(|meta| ConflictInfo {
                name,
                dest_path: dest.to_string_lossy().into_owned(),
                is_dir: meta.is_dir(),
            })
        })
        .collect()
}

// ---------- 貼上進來（虛擬檔案落地） ----------

pub struct PasteProgress {
    pub current: u64,
    pub total: u64,
    pub current_file: String,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub done: bool,
}

fn unique_dest(dest_dir: &Path, name: &str, is_dir: bool) -> PathBuf {
    let (stem, ext) = if is_dir {
        (name.to_string(), None)
    } else {
        let path = Path::new(name);
        match path.extension().and_then(|e| e.to_str()) {
            Some(ext) => (
                path.file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_else(|| name.to_string()),
                Some(ext.to_string()),
            ),
            None => (name.to_string(), None),
        }
    };
    let mut index = 1u32;
    loop {
        let candidate_name = match &ext {
            Some(ext) => format!("{stem} ({index}).{ext}"),
            None => format!("{stem} ({index})"),
        };
        let candidate = dest_dir.join(candidate_name);
        if fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
        index += 1;
    }
}

fn staging_path(dest_dir: &Path, root_name: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nonce = COUNTER.fetch_add(1, Ordering::Relaxed);
    let short: String = root_name.chars().take(40).collect();
    dest_dir.join(format!(
        ".filemgra-paste-tmp-{}-{nonce}-{short}",
        std::process::id()
    ))
}

fn remove_any(path: &Path) -> std::io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    if meta.is_dir() && !meta.file_type().is_symlink() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
}

/// 把單一虛擬檔案的內容串流寫入 writer；回傳寫入 bytes。
fn stream_entry_to(
    object: &IDataObject,
    index: usize,
    writer: &mut File,
    cancel: &AtomicBool,
    on_chunk: &mut dyn FnMut(u64),
) -> Result<u64, String> {
    let fmt = format_etc(
        formats().contents,
        (TYMED_ISTREAM.0 | TYMED_HGLOBAL.0 | TYMED_FILE.0) as u32,
        index as i32,
    );
    let mut medium = unsafe { object.GetData(&fmt) }
        .map_err(|e| format!("FileContents[{index}]: {}", e.message()))?;
    let result = (|| -> Result<u64, String> {
        let mut written = 0u64;
        let mut buf = vec![0u8; CHUNK];
        match medium.tymed {
            t if t == TYMED_ISTREAM.0 as u32 => {
                let stream = unsafe { &*medium.u.pstm }
                    .clone()
                    .ok_or("FileContents stream is null")?;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("CANCELLED".into());
                    }
                    let mut read = 0u32;
                    let hr = unsafe {
                        stream.Read(
                            buf.as_mut_ptr() as *mut core::ffi::c_void,
                            CHUNK as u32,
                            Some(&mut read),
                        )
                    };
                    if hr.is_err() {
                        return Err(format!("FileContents[{index}] read: {hr:?}"));
                    }
                    if read == 0 {
                        break;
                    }
                    writer
                        .write_all(&buf[..read as usize])
                        .map_err(|e| format!("write failed: {e}"))?;
                    written += read as u64;
                    on_chunk(read as u64);
                }
            }
            t if t == TYMED_HGLOBAL.0 as u32 => {
                let bytes = read_hglobal(unsafe { medium.u.hGlobal })?;
                for chunk in bytes.chunks(CHUNK) {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("CANCELLED".into());
                    }
                    writer
                        .write_all(chunk)
                        .map_err(|e| format!("write failed: {e}"))?;
                    written += chunk.len() as u64;
                    on_chunk(chunk.len() as u64);
                }
            }
            t if t == TYMED_FILE.0 as u32 => {
                let name_ptr = unsafe { medium.u.lpszFileName };
                if name_ptr.is_null() {
                    return Err("FileContents file name is null".into());
                }
                let mut units = Vec::new();
                let mut cursor = name_ptr.0;
                unsafe {
                    while *cursor != 0 {
                        units.push(*cursor);
                        cursor = cursor.add(1);
                    }
                }
                let source = PathBuf::from(std::ffi::OsString::from_wide(&units));
                let mut reader = File::open(&source)
                    .map_err(|e| format!("open {}: {e}", source.display()))?;
                loop {
                    if cancel.load(Ordering::Relaxed) {
                        return Err("CANCELLED".into());
                    }
                    let n = reader
                        .read(&mut buf)
                        .map_err(|e| format!("read {}: {e}", source.display()))?;
                    if n == 0 {
                        break;
                    }
                    writer
                        .write_all(&buf[..n])
                        .map_err(|e| format!("write failed: {e}"))?;
                    written += n as u64;
                    on_chunk(n as u64);
                }
            }
            other => return Err(format!("unsupported FileContents tymed {other}")),
        }
        writer.flush().map_err(|e| format!("flush failed: {e}"))?;
        Ok(written)
    })();
    unsafe { ReleaseStgMedium(&mut medium) };
    result
}

fn apply_entry_metadata(path: &Path, entry: &VirtualEntry) {
    if let Some(write_time) = entry.last_write {
        if let Ok(file) = OpenOptions::new().write(true).open(path) {
            unsafe {
                let _ = SetFileTime(
                    HANDLE(file.as_raw_handle()),
                    None,
                    None,
                    Some(&write_time),
                );
            }
        }
    }
    // 只套用唯讀屬性，避免把系統/隱藏等屬性帶進來造成困擾
    const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
    if entry.attributes & FILE_ATTRIBUTE_READONLY != 0 && !entry.is_dir {
        let wide_path = wide_os(path.as_os_str());
        unsafe {
            let _ = SetFileAttributesW(
                PCWSTR(wide_path.as_ptr()),
                FILE_FLAGS_AND_ATTRIBUTES(FILE_ATTRIBUTE_READONLY),
            );
        }
    }
}

pub fn paste_virtual(
    dest_dir: &Path,
    policy: &str,
    sequence: Option<u32>,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(PasteProgress),
) -> Result<OpResult, String> {
    if !dest_dir.is_dir() {
        return Err(format!(
            "destination is not a directory: {}",
            dest_dir.display()
        ));
    }
    if let Some(expected) = sequence {
        let now = unsafe { GetClipboardSequenceNumber() };
        if now != expected {
            return Err(
                "clipboard changed since inspection; please paste again".into(),
            );
        }
    }
    let _ole = OleGuard::new();
    let object = clipboard_object()?;
    paste_virtual_object(&object, dest_dir, policy, cancel, progress)
}

fn paste_virtual_object(
    object: &IDataObject,
    dest_dir: &Path,
    policy: &str,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(PasteProgress),
) -> Result<OpResult, String> {
    let cut = preferred_cut(object);
    let entries = read_virtual_entries(object)?
        .filter(|e| !e.is_empty())
        .ok_or("clipboard has no virtual files")?;

    // 重複相對路徑直接標記失敗，避免後寫覆蓋先寫
    let mut seen_paths: HashSet<PathBuf> = HashSet::new();
    let mut duplicate: HashSet<usize> = HashSet::new();
    for (i, entry) in entries.iter().enumerate() {
        if !seen_paths.insert(entry.relative.clone()) {
            duplicate.insert(i);
        }
    }

    let roots = root_names(&entries);
    let bytes_total: u64 = entries.iter().filter_map(|e| e.size).sum();
    let mut result = OpResult::default();
    let mut bytes_done = 0u64;
    let mut last_emit = Instant::now() - std::time::Duration::from_secs(1);
    let total_roots = roots.len() as u64;

    for (root_index, (root_name, root_is_dir)) in roots.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            result.cancelled = true;
            break;
        }
        let final_path = dest_dir.join(root_name);
        let exists = fs::symlink_metadata(&final_path).is_ok();
        let target_path = if !exists {
            final_path.clone()
        } else {
            match policy {
                "skip" => {
                    result.skipped.push(root_name.clone());
                    continue;
                }
                "overwrite" => final_path.clone(),
                _ => unique_dest(dest_dir, root_name, *root_is_dir),
            }
        };
        // 先寫 staging，整個 root 成功才 rename 到定位；失敗/取消不留半成品
        let staging = staging_path(dest_dir, root_name);
        let root_entries: Vec<(usize, &VirtualEntry)> = entries
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.relative
                    .components()
                    .next()
                    .map(|c| c.as_os_str().to_string_lossy() == *root_name)
                    .unwrap_or(false)
            })
            .collect();

        let mut root_error: Option<String> = None;
        // root 本身是單一檔案時 staging 就是檔案；是目錄時先建目錄
        if *root_is_dir {
            if let Err(e) = fs::create_dir_all(&staging) {
                root_error = Some(format!("create staging dir: {e}"));
            }
        }
        if root_error.is_none() {
            for (entry_index, entry) in &root_entries {
                if cancel.load(Ordering::Relaxed) {
                    root_error = Some("CANCELLED".into());
                    break;
                }
                if duplicate.contains(entry_index) {
                    root_error = Some(format!("duplicate virtual path: {}", entry.raw_name));
                    break;
                }
                // entry.relative 第一層是 root，staging 已代表 root
                let inner: PathBuf = entry.relative.components().skip(1).collect();
                let entry_target = if inner.as_os_str().is_empty() {
                    staging.clone()
                } else {
                    staging.join(&inner)
                };
                progress(PasteProgress {
                    current: root_index as u64,
                    total: total_roots,
                    current_file: entry.raw_name.clone(),
                    bytes_done,
                    bytes_total,
                    done: false,
                });
                if entry.is_dir {
                    if let Err(e) = fs::create_dir_all(&entry_target) {
                        root_error = Some(format!("create {}: {e}", entry.raw_name));
                        break;
                    }
                    continue;
                }
                if let Some(parent) = entry_target.parent() {
                    if let Err(e) = fs::create_dir_all(parent) {
                        root_error = Some(format!("create parent of {}: {e}", entry.raw_name));
                        break;
                    }
                }
                // 單檔先寫 .part，完整且大小相符才 rename，避免 0 byte 假成功
                let part_path = entry_target.with_extension(format!(
                    "{}.filemgra-part",
                    entry_target
                        .extension()
                        .map(|e| e.to_string_lossy().into_owned())
                        .unwrap_or_default()
                ));
                let write_result = (|| -> Result<u64, String> {
                    let mut writer = File::create(&part_path)
                        .map_err(|e| format!("create {}: {e}", entry.raw_name))?;
                    let mut on_chunk = |n: u64| {
                        bytes_done += n;
                        if last_emit.elapsed().as_millis() >= 80 {
                            last_emit = Instant::now();
                            progress(PasteProgress {
                                current: root_index as u64,
                                total: total_roots,
                                current_file: entry.raw_name.clone(),
                                bytes_done,
                                bytes_total,
                                done: false,
                            });
                        }
                    };
                    let written = stream_entry_to(
                        object,
                        *entry_index,
                        &mut writer,
                        cancel,
                        &mut on_chunk,
                    )?;
                    drop(writer);
                    if let Some(expected) = entry.size {
                        if written != expected {
                            return Err(format!(
                                "{} size mismatch: expected {expected}, got {written}",
                                entry.raw_name
                            ));
                        }
                    }
                    fs::rename(&part_path, &entry_target)
                        .map_err(|e| format!("finalize {}: {e}", entry.raw_name))?;
                    Ok(written)
                })();
                match write_result {
                    Ok(_) => apply_entry_metadata(&entry_target, entry),
                    Err(err) => {
                        let _ = fs::remove_file(&part_path);
                        root_error = Some(err);
                        break;
                    }
                }
            }
        }

        match root_error {
            None => {
                // staging → target；overwrite 時先移除舊目標
                let finalize = (|| -> Result<(), String> {
                    if exists && policy == "overwrite" {
                        remove_any(&target_path)
                            .map_err(|e| format!("remove existing {root_name}: {e}"))?;
                    }
                    fs::rename(&staging, &target_path)
                        .map_err(|e| format!("move {root_name} into place: {e}"))
                })();
                match finalize {
                    Ok(()) => {
                        result.succeeded.push(root_name.clone());
                        result
                            .destinations
                            .push(target_path.to_string_lossy().into_owned());
                    }
                    Err(err) => {
                        // 保留 staging 內容不刪，避免資料遺失；回報其位置
                        result.failed.push(Failure {
                            path: root_name.clone(),
                            code: "CLIPBOARD_FAILED".into(),
                            message: format!("{err}; staged copy kept at {}", staging.display()),
                        });
                    }
                }
            }
            Some(err) if err == "CANCELLED" => {
                let _ = remove_any(&staging);
                result.cancelled = true;
                break;
            }
            Some(err) => {
                let _ = remove_any(&staging);
                result.failed.push(Failure {
                    path: root_name.clone(),
                    code: "CLIPBOARD_FAILED".into(),
                    message: err,
                });
            }
        }
        progress(PasteProgress {
            current: root_index as u64 + 1,
            total: total_roots,
            current_file: root_name.clone(),
            bytes_done,
            bytes_total,
            done: false,
        });
    }

    // cut/move：全部成功才通知來源刪除；通知失敗要明說，不假裝已刪
    if cut
        && !result.cancelled
        && result.failed.is_empty()
        && result.skipped.is_empty()
        && !result.succeeded.is_empty()
    {
        if let Err(err) = notify_performed_move(object) {
            result.failed.push(Failure {
                path: "clipboard".into(),
                code: "CLIPBOARD_FAILED".into(),
                message: format!(
                    "files pasted, but source was not notified to delete originals: {err}"
                ),
            });
        }
    }

    progress(PasteProgress {
        current: total_roots,
        total: total_roots,
        current_file: String::new(),
        bytes_done,
        bytes_total,
        done: true,
    });
    Ok(result)
}

fn notify_performed_move(object: &IDataObject) -> Result<(), String> {
    let fmt = formats();
    let effect = DROPEFFECT_MOVE.0;
    let mut errors = Vec::new();
    for cf in [fmt.performed_effect, fmt.paste_succeeded] {
        if cf == 0 {
            continue;
        }
        let format = format_etc(cf, TYMED_HGLOBAL.0 as u32, -1);
        match hglobal_medium(&effect.to_le_bytes()) {
            Ok(medium) => {
                let hr = unsafe { object.SetData(&format, &medium, true) };
                if let Err(e) = hr {
                    // SetData 失敗時 medium 所有權仍在我們手上，必須釋放
                    let mut owned = medium;
                    unsafe { ReleaseStgMedium(&mut owned) };
                    errors.push(e.message());
                }
            }
            Err(e) => errors.push(e.message()),
        }
    }
    if errors.len() == 2 {
        Err(errors.join("; "))
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::core::Interface;

    fn temp_dir(tag: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "filemgra-clip-test-{}-{}-{tag}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_source_tree() -> (PathBuf, Vec<String>) {
        let base = temp_dir("src");
        let root = base.join("資料夾");
        fs::create_dir_all(root.join("子目錄")).unwrap();
        fs::create_dir_all(root.join("空目錄")).unwrap();
        fs::write(root.join("hello.txt"), b"hello virtual clipboard").unwrap();
        fs::write(root.join("子目錄").join("data.bin"), vec![7u8; 300_000]).unwrap();
        let single = base.join("單檔.txt");
        fs::write(&single, "單檔內容".as_bytes()).unwrap();
        (
            base,
            vec![
                root.to_string_lossy().into_owned(),
                single.to_string_lossy().into_owned(),
            ],
        )
    }

    fn data_object_for(paths: &[String], cut: bool) -> IDataObject {
        let (entries, warning) = collect_entries(paths).unwrap();
        assert!(warning.is_none(), "{warning:?}");
        FileDataObject {
            top_paths: paths.to_vec(),
            entries: Arc::new(entries),
            virtual_available: true,
            virtual_only: false,
            cut,
            cut_sources: Vec::new(),
            delete_started: AtomicBool::new(false),
        }
        .into()
    }

    #[test]
    fn hdrop_roundtrip() {
        let paths = vec![
            "C:\\Users\\test\\a file.txt".to_string(),
            "D:\\資料\\b.txt".to_string(),
        ];
        assert_eq!(parse_hdrop(&build_hdrop(&paths)), paths);
    }

    #[test]
    fn descriptor_roundtrip_nested_chinese_empty_dir() {
        let (base, paths) = make_source_tree();
        let (entries, warning) = collect_entries(&paths).unwrap();
        assert!(warning.is_none());
        let parsed = parse_descriptor(&build_descriptor(&entries)).unwrap();
        let names: Vec<String> = parsed
            .iter()
            .map(|e| e.relative.to_string_lossy().into_owned())
            .collect();
        assert!(names.iter().any(|n| n == "資料夾"));
        assert!(names.iter().any(|n| n == "資料夾\\子目錄\\data.bin"));
        assert!(names.iter().any(|n| n == "資料夾\\空目錄"));
        assert!(names.iter().any(|n| n == "單檔.txt"));
        let big = parsed
            .iter()
            .find(|e| e.raw_name.ends_with("data.bin"))
            .unwrap();
        assert_eq!(big.size, Some(300_000));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn data_object_offers_all_formats() {
        let (base, paths) = make_source_tree();
        let object = data_object_for(&paths, false);
        let fmt = formats();
        for cf in [CF_HDROP.0, fmt.descriptor, fmt.preferred_effect, fmt.file_name_w] {
            let requested = format_etc(cf, TYMED_HGLOBAL.0 as u32, -1);
            assert_eq!(unsafe { object.QueryGetData(&requested) }, S_OK, "cf {cf}");
        }
        let contents = format_etc(fmt.contents, TYMED_ISTREAM.0 as u32, 1);
        assert_eq!(unsafe { object.QueryGetData(&contents) }, S_OK);
        // EnumFormatEtc 應列出虛擬檔案格式
        let enumerator = unsafe { object.EnumFormatEtc(DATADIR_GET.0 as u32) }.unwrap();
        let mut listed = Vec::new();
        loop {
            let mut one = [FORMATETC::default()];
            let mut fetched = 0u32;
            let hr = unsafe { enumerator.Next(&mut one, Some(&mut fetched)) };
            if fetched == 0 {
                break;
            }
            listed.push(one[0].cfFormat);
            if hr == S_FALSE {
                break;
            }
        }
        assert!(listed.contains(&fmt.descriptor));
        assert!(listed.contains(&fmt.contents));
        assert!(listed.contains(&CF_HDROP.0));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn virtual_paste_roundtrip_with_conflict_rename() {
        let (base, paths) = make_source_tree();
        let dest = temp_dir("dst");
        // 先放同名檔案觸發衝突，policy=rename 應保留兩份
        fs::write(dest.join("單檔.txt"), b"existing").unwrap();
        let object = data_object_for(&paths, false);
        let cancel = AtomicBool::new(false);
        let mut progress = |_p: PasteProgress| {};
        let result =
            paste_virtual_object(&object, &dest, "rename", &cancel, &mut progress).unwrap();
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        assert_eq!(result.succeeded.len(), 2);
        assert_eq!(
            fs::read(dest.join("資料夾").join("hello.txt")).unwrap(),
            b"hello virtual clipboard"
        );
        assert_eq!(
            fs::read(dest.join("資料夾").join("子目錄").join("data.bin"))
                .unwrap()
                .len(),
            300_000
        );
        assert!(dest.join("資料夾").join("空目錄").is_dir());
        assert_eq!(fs::read(dest.join("單檔.txt")).unwrap(), b"existing");
        assert_eq!(
            fs::read(dest.join("單檔 (1).txt")).unwrap(),
            "單檔內容".as_bytes()
        );
        let _ = fs::remove_dir_all(base);
        let _ = fs::remove_dir_all(dest);
    }

    #[test]
    fn virtual_paste_stream_failure_cleans_staging() {
        let (base, paths) = make_source_tree();
        // 收集 metadata 後刪掉來源檔，模擬串流中斷
        let object = data_object_for(&paths, false);
        fs::remove_file(Path::new(&paths[0]).join("hello.txt")).unwrap();
        let dest = temp_dir("dst-fail");
        let cancel = AtomicBool::new(false);
        let mut progress = |_p: PasteProgress| {};
        let result =
            paste_virtual_object(&object, &dest, "rename", &cancel, &mut progress).unwrap();
        assert_eq!(result.failed.len(), 1);
        assert!(!dest.join("資料夾").exists());
        // staging 不應殘留
        let leftovers: Vec<_> = fs::read_dir(&dest)
            .unwrap()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().contains("filemgra-paste-tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(base);
        let _ = fs::remove_dir_all(dest);
    }

    #[test]
    fn descriptor_rejects_traversal() {
        let entry = CopyEntry {
            source: PathBuf::from("C:\\x.txt"),
            relative: "..\\evil.txt".into(),
            is_dir: false,
            size: 1,
            attributes: 0,
            creation: FILETIME::default(),
            access: FILETIME::default(),
            write: FILETIME::default(),
        };
        assert!(parse_descriptor(&build_descriptor(&[entry])).is_err());
    }
    /// 系統剪貼簿整合測試：會覆寫目前剪貼簿，結束後清空。
    /// 僅在確認剪貼簿可犧牲時手動跑：cargo test -- --ignored system_clipboard
    #[test]
    #[ignore]
    fn system_clipboard_virtual_only_roundtrip() {
        let (base, paths) = make_source_tree();
        let dest = temp_dir("dst-sys");
        // 模擬遠端來源：只有虛擬檔案格式、沒有 CF_HDROP
        let (entries, warning) = collect_entries(&paths).unwrap();
        assert!(warning.is_none());
        let object: IDataObject = FileDataObject {
            top_paths: paths.clone(),
            entries: Arc::new(entries),
            virtual_available: true,
            virtual_only: true,
            cut: false,
            cut_sources: Vec::new(),
            delete_started: AtomicBool::new(false),
        }
        .into();
        send_owner_request(|response| OwnerRequest::Write {
            object: SendDataObject(object.clone()),
            response,
        })
        .unwrap();

        let inspection = inspect(Some(&dest)).unwrap();
        assert_eq!(inspection.kind, "virtual", "{inspection:?}");
        assert!(!inspection.entries.is_empty());

        let cancel = AtomicBool::new(false);
        let mut progress = |_p: PasteProgress| {};
        let result = paste_virtual(
            &dest,
            "rename",
            inspection.sequence,
            &cancel,
            &mut progress,
        )
        .unwrap();
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        assert_eq!(
            fs::read(dest.join("資料夾").join("hello.txt")).unwrap(),
            b"hello virtual clipboard"
        );
        assert!(dest.join("資料夾").join("空目錄").is_dir());

        // 清空剪貼簿，恢復測試前（空）狀態
        flush();
        unsafe {
            use windows::Win32::System::DataExchange::{
                CloseClipboard, EmptyClipboard, OpenClipboard,
            };
            if OpenClipboard(None).is_ok() {
                let _ = EmptyClipboard();
                let _ = CloseClipboard();
            }
        }
        let _ = fs::remove_dir_all(base);
        let _ = fs::remove_dir_all(dest);
    }

}
