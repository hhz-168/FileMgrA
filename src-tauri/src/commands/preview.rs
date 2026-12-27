use crate::error::{AppError, AppResult};
use crate::models::PreviewData;
use base64::Engine;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use tauri::Manager;

const IMAGE_EXTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "tiff", "tif", "avif",
];
const TEXT_EXTS: &[&str] = &[
    "txt",
    "md",
    "markdown",
    "json",
    "toml",
    "yaml",
    "yml",
    "js",
    "mjs",
    "cjs",
    "ts",
    "tsx",
    "jsx",
    "svelte",
    "rs",
    "py",
    "html",
    "htm",
    "css",
    "scss",
    "less",
    "xml",
    "csv",
    "tsv",
    "sh",
    "zsh",
    "bash",
    "log",
    "ini",
    "conf",
    "cfg",
    "env",
    "c",
    "h",
    "cpp",
    "hpp",
    "cc",
    "java",
    "go",
    "rb",
    "php",
    "sql",
    "svg",
    "lock",
    "gitignore",
    "dockerfile",
    "vue",
];
const MAX_TEXT: u64 = 300 * 1024;
const MAX_RANGE_CHUNK: u64 = 4 * 1024 * 1024;

/// 文件類預覽只回傳類型與大小，內容由前端用 read_file_range 分批讀取
fn document_kind(ext: &str) -> Option<&'static str> {
    match ext {
        "pdf" => Some("pdf"),
        "docx" => Some("docx"),
        "xlsx" | "xlsm" | "xls" | "ods" => Some("xlsx"),
        "pptx" => Some("pptx"),
        _ => None,
    }
}

fn document_preview(kind: &str, size: u64) -> PreviewData {
    PreviewData {
        kind: kind.into(),
        content: None,
        data_url: None,
        size,
        truncated: false,
    }
}

fn extension_of(path: &Path) -> String {
    path.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn is_image_ext(ext: &str) -> bool {
    IMAGE_EXTS.contains(&ext)
}

/// 將 RGB 影像編碼成 JPEG bytes（品質 82）
fn encode_rgb_jpeg(rgb: &image::RgbImage) -> Option<Vec<u8>> {
    let (width, height) = rgb.dimensions();
    if width == 0 || height == 0 {
        return None;
    }
    let mut buf: Vec<u8> = Vec::with_capacity((width as usize * height as usize / 4).max(1024));
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut buf, 82);
    encoder
        .encode(rgb.as_raw(), width, height, image::ExtendedColorType::Rgb8)
        .ok()?;
    Some(buf)
}

/// 後備方案：用 image crate 解碼、縮放後編碼成 JPEG
fn fallback_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
    let img = image::open(path).ok()?;
    let thumb = img.thumbnail(max_side, max_side).to_rgb8();
    encode_rgb_jpeg(&thumb)
}

/// 由記憶體中的圖片位元組產生縮圖（SFTP／遠端預覽用）
fn fallback_thumbnail_bytes(bytes: &[u8], max_side: u32) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let thumb = img.thumbnail(max_side, max_side).to_rgb8();
    encode_rgb_jpeg(&thumb)
}

// ============================================================================
// macOS：ImageIO（圖片，支援 HEIC/RAW、EXIF 方向）+ QuickLook（影片/PDF/Office）
// ============================================================================
#[cfg(target_os = "macos")]
mod macos_native {
    use std::ffi::{c_char, c_void};
    use std::path::Path;

    type CFTypeRef = *const c_void;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFBooleanTrue: CFTypeRef;
        fn CFRelease(cf: CFTypeRef);
        fn CFNumberCreate(
            allocator: CFTypeRef,
            the_type: i32,
            value_ptr: *const c_void,
        ) -> CFTypeRef;
        fn CFStringCreateWithCString(
            allocator: CFTypeRef,
            c_str: *const c_char,
            encoding: u32,
        ) -> CFTypeRef;
        fn CFURLCreateFromFileSystemRepresentation(
            allocator: CFTypeRef,
            buffer: *const u8,
            buf_len: isize,
            is_directory: u8,
        ) -> CFTypeRef;
        fn CFDictionaryCreate(
            allocator: CFTypeRef,
            keys: *const CFTypeRef,
            values: *const CFTypeRef,
            num_values: isize,
            key_callbacks: *const c_void,
            value_callbacks: *const c_void,
        ) -> CFTypeRef;
        fn CFDataCreateMutable(allocator: CFTypeRef, capacity: isize) -> *mut c_void;
        fn CFDataGetBytePtr(data: CFTypeRef) -> *const u8;
        fn CFDataGetLength(data: CFTypeRef) -> isize;
    }

    #[link(name = "QuickLookThumbnailing", kind = "framework")]
    unsafe extern "C" {}

    #[link(name = "ImageIO", kind = "framework")]
    unsafe extern "C" {
        static kCGImageSourceCreateThumbnailFromImageAlways: CFTypeRef;
        static kCGImageSourceThumbnailMaxPixelSize: CFTypeRef;
        static kCGImageSourceCreateThumbnailWithTransform: CFTypeRef;
        fn CGImageSourceCreateWithURL(url: CFTypeRef, options: CFTypeRef) -> CFTypeRef;
        fn CGImageSourceCreateThumbnailAtIndex(
            source: CFTypeRef,
            index: usize,
            options: CFTypeRef,
        ) -> CFTypeRef;
        fn CGImageDestinationCreateWithData(
            data: *mut c_void,
            type_: CFTypeRef,
            count: usize,
            options: CFTypeRef,
        ) -> *mut c_void;
        fn CGImageDestinationAddImage(dest: *mut c_void, image: CFTypeRef, properties: CFTypeRef);
        fn CGImageDestinationFinalize(dest: *mut c_void) -> bool;
    }

    struct CfGuard(CFTypeRef);
    impl Drop for CfGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe { CFRelease(self.0) };
            }
        }
    }

    /// 把 CGImageRef 編碼成 JPEG bytes
    pub fn cgimage_to_jpeg(image: CFTypeRef) -> Option<Vec<u8>> {
        if image.is_null() {
            return None;
        }
        unsafe {
            let data = CfGuard(CFDataCreateMutable(std::ptr::null(), 0));
            if data.0.is_null() {
                return None;
            }
            let jpeg_type = CfGuard(CFStringCreateWithCString(
                std::ptr::null(),
                c"public.jpeg".as_ptr(),
                0x0800_0100, // kCFStringEncodingUTF8
            ));
            if jpeg_type.0.is_null() {
                return None;
            }
            let dest = CGImageDestinationCreateWithData(
                data.0 as *mut c_void,
                jpeg_type.0,
                1,
                std::ptr::null(),
            );
            if dest.is_null() {
                return None;
            }
            CGImageDestinationAddImage(dest, image, std::ptr::null());
            if !CGImageDestinationFinalize(dest) {
                return None;
            }
            let len = CFDataGetLength(data.0);
            if len <= 0 {
                return None;
            }
            let ptr = CFDataGetBytePtr(data.0);
            if ptr.is_null() {
                return None;
            }
            Some(std::slice::from_raw_parts(ptr, len as usize).to_vec())
        }
    }

    /// 使用 ImageIO 直接解碼到縮圖尺寸（不完整解碼大圖，速度很快）
    pub fn imageio_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
        let path_bytes = path.to_string_lossy().into_owned();
        let bytes = path_bytes.as_bytes();
        unsafe {
            let url = CfGuard(CFURLCreateFromFileSystemRepresentation(
                std::ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                0,
            ));
            if url.0.is_null() {
                return None;
            }
            let source = CfGuard(CGImageSourceCreateWithURL(url.0, std::ptr::null()));
            if source.0.is_null() {
                return None;
            }

            let max_size = max_side as i32;
            let number = CfGuard(CFNumberCreate(
                std::ptr::null(),
                3, // kCFNumberSInt32Type
                &max_size as *const i32 as *const c_void,
            ));
            if number.0.is_null() {
                return None;
            }

            let keys: [CFTypeRef; 3] = [
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceThumbnailMaxPixelSize,
            ];
            let values: [CFTypeRef; 3] = [kCFBooleanTrue, kCFBooleanTrue, number.0];
            // NULL callbacks：以指標相等比對，keys/values 在此都保持存活
            let options = CfGuard(CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                3,
                std::ptr::null(),
                std::ptr::null(),
            ));
            if options.0.is_null() {
                return None;
            }
            let image = CfGuard(CGImageSourceCreateThumbnailAtIndex(source.0, 0, options.0));
            if image.0.is_null() {
                return None;
            }
            cgimage_to_jpeg(image.0)
        }
    }

    /// 使用 QuickLook 產生任何檔案類型（影片、PDF、Office…）的縮圖
    pub fn quicklook_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
        use block2::RcBlock;
        use objc2::msg_send;
        use objc2::rc::autoreleasepool;
        use objc2::runtime::{AnyClass, AnyObject};
        use objc2_core_foundation::CGSize;
        use objc2_foundation::{NSString, NSURL};
        use std::sync::mpsc;
        use std::time::Duration;

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let path_string = path.to_string_lossy().to_string();

        autoreleasepool(|_| unsafe {
            let Some(generator_cls) = AnyClass::get(c"QLThumbnailGenerator") else {
                return;
            };
            let Some(request_cls) = AnyClass::get(c"QLThumbnailGenerationRequest") else {
                return;
            };
            let generator: *mut AnyObject = msg_send![generator_cls, sharedGenerator];
            if generator.is_null() {
                return;
            }
            let url = NSURL::fileURLWithPath(&NSString::from_str(&path_string));
            let size = CGSize {
                width: max_side as f64,
                height: max_side as f64,
            };
            let alloc: *mut AnyObject = msg_send![request_cls, alloc];
            if alloc.is_null() {
                return;
            }
            // 只要求真正的縮圖（LowQuality | Thumbnail | HighQuality），不要圖示
            let request: *mut AnyObject = msg_send![
                alloc,
                initWithFileAtURL: &*url,
                size: size,
                scale: 1.0f64,
                representationTypes: 6usize
            ];
            if request.is_null() {
                return;
            }

            let handler = RcBlock::new(move |thumbnail: *mut AnyObject, _error: *mut AnyObject| {
                if thumbnail.is_null() {
                    return;
                }
                let cg: CFTypeRef = msg_send![thumbnail, CGImage];
                if let Some(bytes) = cgimage_to_jpeg(cg) {
                    let _ = tx.send(bytes);
                }
            });
            let _: () = msg_send![
                generator,
                generateBestRepresentationForRequest: request,
                completionHandler: &*handler
            ];
        });

        rx.recv_timeout(Duration::from_millis(1500)).ok()
    }
}

// ============================================================================
// Windows：Shell 縮圖處理器（IShellItemImageFactory）
// ============================================================================
#[cfg(target_os = "windows")]
mod windows_native {
    use super::encode_rgb_jpeg;
    use std::ffi::c_void;
    use std::mem::size_of;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use windows::Win32::Foundation::SIZE;
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAP, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC,
        DeleteObject, GetDIBits, GetObjectW, HGDIOBJ, SelectObject,
    };
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    use windows::Win32::UI::Shell::{
        IShellItemImageFactory, SHCreateItemFromParsingName, SIIGBF, SIIGBF_BIGGERSIZEOK,
        SIIGBF_THUMBNAILONLY,
    };
    use windows::core::PCWSTR;

    pub fn shell_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
        let wide: Vec<u16> = path
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        unsafe {
            // 允許失敗（例如執行緒已初始化為其他模式）
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let factory: IShellItemImageFactory =
                SHCreateItemFromParsingName(PCWSTR(wide.as_ptr()), None).ok()?;
            let size = SIZE {
                cx: max_side as i32,
                cy: max_side as i32,
            };
            let flags = SIIGBF(SIIGBF_BIGGERSIZEOK.0 | SIIGBF_THUMBNAILONLY.0);
            let hbitmap = factory.GetImage(size, flags).ok()?;

            let mut bm = BITMAP::default();
            if GetObjectW(
                HGDIOBJ(hbitmap.0),
                size_of::<BITMAP>() as i32,
                Some(&mut bm as *mut _ as *mut c_void),
            ) == 0
            {
                let _ = DeleteObject(HGDIOBJ(hbitmap.0));
                return None;
            }
            let width = bm.bmWidth;
            let height = bm.bmHeight;
            if width <= 0 || height <= 0 || width > 4096 || height > 4096 {
                let _ = DeleteObject(HGDIOBJ(hbitmap.0));
                return None;
            }

            let hdc = CreateCompatibleDC(None);
            let old = SelectObject(hdc, HGDIOBJ(hbitmap.0));
            let mut bmi = BITMAPINFO::default();
            bmi.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height, // 由上而下
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            };
            let mut buf = vec![0u8; width as usize * height as usize * 4];
            let lines = GetDIBits(
                hdc,
                hbitmap,
                0,
                height as u32,
                Some(buf.as_mut_ptr() as *mut c_void),
                &mut bmi,
                DIB_RGB_COLORS,
            );
            let _ = SelectObject(hdc, old);
            let _ = DeleteDC(hdc);
            let _ = DeleteObject(HGDIOBJ(hbitmap.0));
            if lines == 0 {
                return None;
            }

            // BGRA -> RGB（縮圖可能含透明背景，合成到白底）
            let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
            for px in buf.chunks_exact(4) {
                let b = px[0] as u32;
                let g = px[1] as u32;
                let r = px[2] as u32;
                let a = px[3] as u32;
                if a == 255 {
                    rgb.extend_from_slice(&[r as u8, g as u8, b as u8]);
                } else {
                    let inv = 255 - a;
                    rgb.extend_from_slice(&[
                        ((r * a + 255 * inv) / 255) as u8,
                        ((g * a + 255 * inv) / 255) as u8,
                        ((b * a + 255 * inv) / 255) as u8,
                    ]);
                }
            }
            let img = image::RgbImage::from_raw(width as u32, height as u32, rgb)?;
            encode_rgb_jpeg(&img)
        }
    }
}

// ============================================================================
// Linux：freedesktop 縮圖快取 / gdk-pixbuf-thumbnailer
// ============================================================================
#[cfg(target_os = "linux")]
mod linux_native {
    use super::encode_rgb_jpeg;
    use crate::util::percent_encode_path;
    use std::path::Path;
    use std::process::Command;

    fn freedesktop_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
        use md5::{Digest, Md5};
        let uri = format!("file://{}", percent_encode_path(&path.to_string_lossy()));
        let mut hasher = Md5::new();
        hasher.update(uri.as_bytes());
        let digest = hasher.finalize();
        let name: String = digest.iter().map(|b| format!("{b:02x}")).collect();

        let cache_home = std::env::var("XDG_CACHE_HOME")
            .map(std::path::PathBuf::from)
            .ok()
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".cache")))?;
        let sub = if max_side > 256 {
            "x-large"
        } else if max_side > 128 {
            "large"
        } else {
            "normal"
        };
        let candidate = cache_home
            .join("thumbnails")
            .join(sub)
            .join(format!("{name}.png"));
        let img = image::open(candidate).ok()?;
        let resized = img.thumbnail(max_side, max_side).to_rgb8();
        encode_rgb_jpeg(&resized)
    }

    fn gdk_pixbuf_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
        let out = std::env::temp_dir().join(format!(
            "filemgra-thumb-{}-{}.png",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()?
                .as_nanos()
        ));
        let status = Command::new("gdk-pixbuf-thumbnailer")
            .arg("-s")
            .arg(max_side.to_string())
            .arg(path)
            .arg(&out)
            .status()
            .ok()?;
        if !status.success() {
            let _ = std::fs::remove_file(&out);
            return None;
        }
        let img = image::open(&out).ok();
        let _ = std::fs::remove_file(&out);
        let resized = img?.thumbnail(max_side, max_side).to_rgb8();
        encode_rgb_jpeg(&resized)
    }

    pub fn native_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
        freedesktop_thumbnail(path, max_side).or_else(|| gdk_pixbuf_thumbnail(path, max_side))
    }
}

/// 優先使用各平台原生縮圖機制，失敗時退回 image crate
pub(crate) fn produce_thumbnail(path: &Path, max_side: u32) -> Option<Vec<u8>> {
    #[cfg(target_os = "macos")]
    {
        if let Some(bytes) = macos_native::imageio_thumbnail(path, max_side) {
            return Some(bytes);
        }
        if let Some(bytes) = macos_native::quicklook_thumbnail(path, max_side) {
            return Some(bytes);
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(bytes) = windows_native::shell_thumbnail(path, max_side) {
            return Some(bytes);
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Some(bytes) = linux_native::native_thumbnail(path, max_side) {
            return Some(bytes);
        }
    }
    let _ = path;
    let _ = max_side;
    fallback_thumbnail(path, max_side)
}

fn jpeg_data_url(bytes: &[u8]) -> String {
    let b64 = base64::engine::general_purpose::STANDARD.encode(bytes);
    format!("data:image/jpeg;base64,{b64}")
}

/// 計算縮圖磁碟快取路徑（依路徑、大小、修改時間、尺寸雜湊）
fn cache_path(app: &tauri::AppHandle, path: &Path, max_side: u32) -> Option<PathBuf> {
    let meta = fs::metadata(path).ok()?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for &b in bytes {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    feed(path.to_string_lossy().as_bytes());
    feed(&meta.len().to_le_bytes());
    if let Ok(mtime) = meta.modified()
        && let Ok(d) = mtime.duration_since(std::time::UNIX_EPOCH)
    {
        feed(&d.as_nanos().to_le_bytes());
    }
    feed(&max_side.to_le_bytes());
    let dir = app.path().app_cache_dir().ok()?.join("thumbnails");
    let _ = fs::create_dir_all(&dir);
    Some(dir.join(format!("{hash:016x}.jpg")))
}

const THUMB_CACHE_MAX_FILES: usize = 1500;
static THUMB_WRITE_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// 每累積一定寫入次數才掃描一次快取目錄，超過上限時刪除最舊的檔案
fn maybe_prune_thumb_cache(cache_file: &Path) {
    use std::sync::atomic::Ordering;
    let count = THUMB_WRITE_COUNTER.fetch_add(1, Ordering::Relaxed) + 1;
    if !count.is_multiple_of(100) {
        return;
    }
    let Some(dir) = cache_file.parent() else {
        return;
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, PathBuf)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !path.extension().is_some_and(|ext| ext == "jpg") {
                return None;
            }
            let modified = entry
                .metadata()
                .and_then(|meta| meta.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            Some((modified, path))
        })
        .collect();
    if files.len() <= THUMB_CACHE_MAX_FILES {
        return;
    }
    files.sort_by_key(|(modified, _)| *modified);
    let remove_count = files.len() - THUMB_CACHE_MAX_FILES;
    for (_, path) in files.into_iter().take(remove_count) {
        let _ = fs::remove_file(path);
    }
}

#[tauri::command]
pub async fn read_preview(
    app: tauri::AppHandle,
    path: String,
    max_side: Option<u32>,
) -> AppResult<PreviewData> {
    if crate::commands::sftp::is_sftp_path(&path) {
        let info = crate::commands::sftp::get_file_info(&path).await?;
        if info.is_dir {
            return Ok(PreviewData {
                kind: "none".into(),
                content: None,
                data_url: None,
                size: 0,
                truncated: false,
            });
        }
        let ext = info.extension.unwrap_or_default();
        let size = info.size;
        if is_image_ext(&ext) {
            let side = max_side.unwrap_or(900).clamp(64, 2048);
            if size <= 64 * 1024 * 1024 {
                let bytes = crate::commands::sftp::read_file_bytes(&path, 64 * 1024 * 1024).await?;
                if let Some(thumb) = fallback_thumbnail_bytes(&bytes, side) {
                    return Ok(PreviewData {
                        kind: "image".into(),
                        content: None,
                        data_url: Some(jpeg_data_url(&thumb)),
                        size,
                        truncated: false,
                    });
                }
            }
        }
        if let Some(kind) = document_kind(&ext) {
            return Ok(document_preview(kind, size));
        }
        if TEXT_EXTS.contains(&ext.as_str()) || size <= 64 * 1024 {
            let buf = crate::commands::sftp::read_file_bytes(&path, MAX_TEXT).await?;
            if !buf.contains(&0) {
                let truncated = size > MAX_TEXT;
                let text = match String::from_utf8(buf) {
                    Ok(text) => Some(text),
                    Err(err) if truncated && err.utf8_error().error_len().is_none() => {
                        let valid = err.utf8_error().valid_up_to();
                        let bytes = err.into_bytes();
                        String::from_utf8(bytes[..valid].to_vec()).ok()
                    }
                    Err(_) => None,
                };
                if let Some(text) = text {
                    return Ok(PreviewData {
                        kind: "text".into(),
                        content: Some(text),
                        data_url: None,
                        size,
                        truncated,
                    });
                }
            }
        }
        return Ok(PreviewData {
            kind: "none".into(),
            content: None,
            data_url: None,
            size,
            truncated: false,
        });
    }
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let meta = fs::metadata(&p).map_err(|err| AppError::from_io(&err, Some(&p)))?;
        if meta.is_dir() {
            return Ok(PreviewData {
                kind: "none".into(),
                content: None,
                data_url: None,
                size: 0,
                truncated: false,
            });
        }
        let ext = extension_of(&p);

        if is_image_ext(&ext) {
            let side = max_side.unwrap_or(900).clamp(64, 2048);
            let cache = cache_path(&app, &p, side);
            if let Some(cache_file) = &cache
                && let Ok(cached) = fs::read(cache_file)
                && !cached.is_empty()
            {
                return Ok(PreviewData {
                    kind: "image".into(),
                    content: None,
                    data_url: Some(jpeg_data_url(&cached)),
                    size: meta.len(),
                    truncated: false,
                });
            }
            if let Some(bytes) = produce_thumbnail(&p, side) {
                if let Some(cache_file) = &cache {
                    let tmp = cache_file.with_extension(format!("jpg.tmp-{}", std::process::id()));
                    if fs::write(&tmp, &bytes).is_ok() {
                        if fs::rename(&tmp, cache_file).is_err() {
                            let _ = fs::remove_file(&tmp);
                        }
                    } else {
                        let _ = fs::remove_file(&tmp);
                    }
                    maybe_prune_thumb_cache(cache_file);
                }
                return Ok(PreviewData {
                    kind: "image".into(),
                    content: None,
                    data_url: Some(jpeg_data_url(&bytes)),
                    size: meta.len(),
                    truncated: false,
                });
            }
        }

        if let Some(kind) = document_kind(&ext) {
            return Ok(document_preview(kind, meta.len()));
        }

        if TEXT_EXTS.contains(&ext.as_str()) || meta.len() <= 64 * 1024 {
            let file = fs::File::open(&p).map_err(|err| AppError::from_io(&err, Some(&p)))?;
            let mut buf = Vec::new();
            file.take(MAX_TEXT)
                .read_to_end(&mut buf)
                .map_err(|err| AppError::from_io(&err, Some(&p)))?;
            if !buf.contains(&0) {
                let truncated = meta.len() > MAX_TEXT;
                let text = match String::from_utf8(buf) {
                    Ok(text) => Some(text),
                    // 截斷點落在多位元組字元中間時，丟掉結尾不完整的那個字元
                    Err(err) if truncated && err.utf8_error().error_len().is_none() => {
                        let valid = err.utf8_error().valid_up_to();
                        let bytes = err.into_bytes();
                        String::from_utf8(bytes[..valid].to_vec()).ok()
                    }
                    Err(_) => None,
                };
                if let Some(text) = text {
                    return Ok(PreviewData {
                        kind: "text".into(),
                        content: Some(text),
                        data_url: None,
                        size: meta.len(),
                        truncated,
                    });
                }
            }
        }

        Ok(PreviewData {
            kind: "none".into(),
            content: None,
            data_url: None,
            size: meta.len(),
            truncated: false,
        })
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn read_file_range(
    path: String,
    offset: u64,
    length: u64,
) -> AppResult<tauri::ipc::Response> {
    let length = length.min(MAX_RANGE_CHUNK);
    if crate::commands::sftp::is_sftp_path(&path) {
        let bytes = crate::commands::sftp::read_file_range(&path, offset, length).await?;
        return Ok(tauri::ipc::Response::new(bytes));
    }
    tauri::async_runtime::spawn_blocking(move || {
        use std::io::{Seek, SeekFrom};
        let p = PathBuf::from(&path);
        let mut file = fs::File::open(&p).map_err(|err| AppError::from_io(&err, Some(&p)))?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|err| AppError::from_io(&err, Some(&p)))?;
        let mut buf = Vec::with_capacity(length as usize);
        file.take(length)
            .read_to_end(&mut buf)
            .map_err(|err| AppError::from_io(&err, Some(&p)))?;
        Ok(tauri::ipc::Response::new(buf))
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[tauri::command]
pub async fn get_thumbnail(
    app: tauri::AppHandle,
    path: String,
    size: Option<u32>,
) -> AppResult<Option<String>> {
    if crate::commands::sftp::is_sftp_path(&path) {
        let side = size.unwrap_or(96).clamp(32, 512);
        let info = crate::commands::sftp::get_file_info(&path).await?;
        if info.is_dir || info.size > 64 * 1024 * 1024 {
            return Ok(None);
        }
        let bytes = crate::commands::sftp::read_file_bytes(&path, 64 * 1024 * 1024).await?;
        return Ok(fallback_thumbnail_bytes(&bytes, side).map(|b| jpeg_data_url(&b)));
    }
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let side = size.unwrap_or(96).clamp(32, 512);
        let cache = cache_path(&app, &p, side);
        if let Some(cache_file) = &cache
            && let Ok(bytes) = fs::read(cache_file)
            && !bytes.is_empty()
        {
            return Ok(Some(jpeg_data_url(&bytes)));
        }
        let Some(bytes) = produce_thumbnail(&p, side) else {
            return Ok(None);
        };
        if let Some(cache_file) = &cache {
            // 原子寫入：先寫暫存檔再 rename，避免同時讀到寫一半的檔案
            let tmp = cache_file.with_extension(format!("jpg.tmp-{}", std::process::id()));
            if fs::write(&tmp, &bytes).is_ok() {
                if fs::rename(&tmp, cache_file).is_err() {
                    let _ = fs::remove_file(&tmp);
                }
            } else {
                let _ = fs::remove_file(&tmp);
            }
            maybe_prune_thumb_cache(cache_file);
        }
        Ok(Some(jpeg_data_url(&bytes)))
    })
    .await
    .map_err(|err| AppError::new("TASK_ERROR", err.to_string()))?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("filemgra-test-{}-{name}", std::process::id()))
    }

    #[test]
    fn thumbnail_generates_jpeg_for_image() {
        let path = tmp_path("sample.png");
        let img = image::RgbImage::from_fn(320, 200, |x, y| {
            image::Rgb([(x % 255) as u8, (y % 255) as u8, 120])
        });
        img.save(&path).unwrap();
        let bytes = produce_thumbnail(&path, 128).expect("thumbnail bytes");
        let _ = std::fs::remove_file(&path);
        assert_eq!(&bytes[0..2], &[0xFF, 0xD8], "should be JPEG");
        assert!(bytes.len() > 200);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn quicklook_generates_thumbnail_for_pdf() {
        let path = tmp_path("sample.pdf");
        let pdf = b"%PDF-1.4\n1 0 obj<< /Type /Catalog /Pages 2 0 R >>endobj\n2 0 obj<< /Type /Pages /Kids [3 0 R] /Count 1 >>endobj\n3 0 obj<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>endobj\n4 0 obj<< /Length 35 >>stream\nBT /F1 18 Tf 20 100 Td (Hello) Tj ET\nendstream\nendobj\nxref\n0 5\ntrailer<< /Root 1 0 R /Size 5 >>\n%%EOF\n";
        std::fs::write(&path, pdf).unwrap();
        let bytes = macos_native::quicklook_thumbnail(&path, 160);
        let _ = std::fs::remove_file(&path);
        assert!(bytes.is_some(), "quicklook should return a thumbnail");
        if let Some(bytes) = bytes {
            assert_eq!(&bytes[0..2], &[0xFF, 0xD8]);
        }
    }
}
