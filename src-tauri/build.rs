use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

fn mime_for(path: &str) -> &'static str {
    match Path::new(path)
        .extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        "wasm" => "application/wasm",
        _ => "application/octet-stream",
    }
}

fn collect_files(dir: &Path, root: &Path, out: &mut Vec<PathBuf>) {
    collect_files_inner(dir, root, out, 0);
}

fn collect_files_inner(dir: &Path, root: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 16 {
        panic!("phone assets: directory nesting too deep under {}", dir.display());
    }
    let entries = fs::read_dir(dir)
        .unwrap_or_else(|err| panic!("phone assets: cannot read {}: {err}", dir.display()));
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        // 不跟隨 symlink，避免迴圈或把 build 外檔案嵌入 binary。
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_files_inner(&path, root, out, depth + 1);
        } else if meta.is_file() {
            out.push(path);
        }
    }
    let _ = root;
}

/// 把 SvelteKit build 產物 gzip 後嵌入 binary，供「分享給手機」HTTP server 提供。
/// Tauri 安裝版的 frontendDist 不是一般檔案目錄，手機瀏覽器無法直接讀取，
/// 因此在編譯期複製一份壓縮資產；release 流程的 beforeBuildCommand 會先跑
/// pnpm build，確保 ../build 是最新產物。dev 若尚未 build，資產表為空，
/// server 會回傳明確錯誤頁而不是假裝可用。
fn embed_phone_assets() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let build_dir = manifest_dir.join("../build");
    let out_dir = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let assets_dir = out_dir.join("phone_assets");
    let _ = fs::remove_dir_all(&assets_dir);
    fs::create_dir_all(&assets_dir).expect("create phone assets dir");

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", build_dir.display());
    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("../.svelte-kit/output/client/.vite/manifest.json").display()
    );
    println!(
        "cargo:rerun-if-changed={}",
        manifest_dir.join("../.svelte-kit/generated/client-optimized/app.js").display()
    );

    let mut files = Vec::new();
    if build_dir.is_dir() {
        collect_files(&build_dir, &build_dir, &mut files);
        // 只嵌入手機入口實際需要的資產 closure（layout + phone route + entry），
        // 排除桌面主頁、PDF/XLSX worker 等手機不會載入的大 chunk；
        // manifest 不存在時退回嵌入全部，確保功能可用。
        if let Some(needed) = phone_asset_closure(&manifest_dir) {
            files.retain(|file| {
                let rel = file
                    .strip_prefix(&build_dir)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                needed.contains(&rel)
            });
            // closure 內的資產缺一不可；缺失代表 build 不完整，
            // 直接讓編譯失敗並說明，不要產出手機頁壞掉的 binary。
            let present: std::collections::HashSet<String> = files
                .iter()
                .map(|file| {
                    file.strip_prefix(&build_dir)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .collect();
            let missing: Vec<&String> = needed
                .iter()
                .filter(|rel| !present.contains(*rel))
                .collect();
            if !missing.is_empty() {
                panic!(
                    "phone assets: build output is incomplete, missing {missing:?}; run pnpm build first"
                );
            }
        }
    }

    let mut generated = String::new();
    generated.push_str("pub static PHONE_ASSETS: &[(&str, &str, &[u8], u64)] = &[\n");
    for (index, file) in files.iter().enumerate() {
        let rel = file
            .strip_prefix(&build_dir)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let raw = fs::read(file)
            .unwrap_or_else(|err| panic!("phone assets: cannot read {}: {err}", file.display()));
        let gz_path = assets_dir.join(format!("{index}.gz"));
        let gz_file = fs::File::create(&gz_path).expect("create gzip asset");
        let mut encoder =
            flate2::write::GzEncoder::new(gz_file, flate2::Compression::best());
        encoder.write_all(&raw).expect("gzip phone asset");
        encoder.finish().expect("finish gzip phone asset");
        generated.push_str(&format!(
            "    ({rel:?}, {:?}, include_bytes!(concat!(env!(\"OUT_DIR\"), \"/phone_assets/{index}.gz\")), {}),\n",
            mime_for(&rel),
            raw.len()
        ));
    }
    generated.push_str("];\n");

    let index_src = build_dir.join("index.html");
    let index_bytes = match fs::read(&index_src) {
        Ok(bytes) => bytes,
        Err(_) if !build_dir.is_dir() => {
            println!("cargo:warning=phone assets: ../build not found; phone share page will show a not-built notice until pnpm build runs");
            b"<!doctype html><html><body>Phone share frontend is not built yet. Run pnpm build first.</body></html>"
                .to_vec()
        }
        Err(err) => panic!(
            "phone assets: cannot read {}: {err}; run pnpm build first",
            index_src.display()
        ),
    };
    fs::write(out_dir.join("phone_index.html"), index_bytes).expect("write phone index");
    fs::write(out_dir.join("phone_assets.rs"), generated).expect("write phone assets table");
}

fn main() {
    embed_phone_assets();
    tauri_build::build()
}

fn route_node(app_js: &str, route: &str) -> Option<u32> {
    let needle = format!("\"{route}\": [");
    let start = app_js.find(&needle)? + needle.len();
    let digits: String = app_js[start..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

fn phone_asset_closure(manifest_dir: &Path) -> Option<std::collections::HashSet<String>> {
    let app_js = fs::read_to_string(
        manifest_dir.join("../.svelte-kit/generated/client-optimized/app.js"),
    )
    .ok()?;
    let phone_node = route_node(&app_js, "/phone")?;
    let desktop_node = route_node(&app_js, "/");
    let manifest_text = fs::read_to_string(
        manifest_dir.join("../.svelte-kit/output/client/.vite/manifest.json"),
    )
    .ok()?;
    let manifest: serde_json::Value = serde_json::from_str(&manifest_text).ok()?;
    let object = manifest.as_object()?;

    let mut needed: std::collections::HashSet<String> = [
        "index.html".to_string(),
        "favicon.png".to_string(),
        "brand-icon.png".to_string(),
    ]
    .into_iter()
    .collect();
    let mut visited: std::collections::HashSet<String> = Default::default();
    let mut stack: Vec<String> = vec![
        ".svelte-kit/generated/client-optimized/app.js".to_string(),
        ".svelte-kit/generated/client-optimized/nodes/0.js".to_string(),
        ".svelte-kit/generated/client-optimized/nodes/1.js".to_string(),
        format!(".svelte-kit/generated/client-optimized/nodes/{phone_node}.js"),
    ];
    while let Some(key) = stack.pop() {
        if !visited.insert(key.clone()) {
            continue;
        }
        if let Some(desktop) = desktop_node {
            if key == format!(".svelte-kit/generated/client-optimized/nodes/{desktop}.js") {
                continue;
            }
        }
        let Some(entry) = object.get(&key) else {
            continue;
        };
        if let Some(file) = entry.get("file").and_then(|value| value.as_str()) {
            needed.insert(file.to_string());
        }
        for field in ["css", "assets"] {
            if let Some(items) = entry.get(field).and_then(|value| value.as_array()) {
                for item in items {
                    if let Some(file) = item.as_str() {
                        needed.insert(file.to_string());
                    }
                }
            }
        }
        for field in ["imports", "dynamicImports"] {
            if let Some(items) = entry.get(field).and_then(|value| value.as_array()) {
                for item in items {
                    if let Some(next) = item.as_str() {
                        stack.push(next.to_string());
                    }
                }
            }
        }
    }
    // entry/start chunk 不在 manifest 的 imports 裡，index.html 直接引用。
    if let Ok(entries) = fs::read_dir(manifest_dir.join("../build/_app/immutable/entry")) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            needed.insert(format!("_app/immutable/entry/{name}"));
        }
    }
    Some(needed)
}
