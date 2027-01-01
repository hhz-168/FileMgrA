import type { DirEntryInfo, SortDir, SortKey } from "./types";

/// Windows「電腦」（本機）虛擬檢視的內部路徑
export const COMPUTER_PATH = "computer://";

export function isWindowsOs(): boolean {
  if (typeof navigator === "undefined") return false;
  return /Win/i.test(navigator.platform || "") || /Windows/i.test(navigator.userAgent || "");
}

export function isComputerPath(path: string | null | undefined): boolean {
  return isWindowsOs() && path === COMPUTER_PATH;
}

/// 若為 Windows 磁碟根目錄（`C:`、`C:\`），回傳大寫磁碟機代號；子路徑回傳 null
export function windowsDriveLetter(path: string): string | null {
  const match = /^([A-Za-z]):[\\/]?$/.exec(path.trim());
  return match ? match[1].toUpperCase() : null;
}

export function formatSize(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB", "PB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  return `${value.toFixed(value >= 10 ? 1 : 2)} ${units[unit]}`;
}

export function formatDate(ms: number | null | undefined, locale: string): string {
  if (ms == null) return "—";
  try {
    return new Intl.DateTimeFormat(locale, {
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
    }).format(new Date(ms));
  } catch {
    return new Date(ms).toLocaleString();
  }
}

export function basename(path: string): string {
  if (!path) return "";
  const cleaned = path.replace(/[\\/]+$/, "");
  if (!cleaned) return path;
  const parts = cleaned.split(/[\\/]/);
  return parts[parts.length - 1] || path;
}

export function dirname(path: string): string {
  const cleaned = path.replace(/[\\/]+$/, "");
  const index = Math.max(cleaned.lastIndexOf("/"), cleaned.lastIndexOf("\\"));
  if (index <= 0) return cleaned.startsWith("/") ? "/" : "";
  // Windows drive root e.g. C:\foo -> C:\
  if (index === 2 && cleaned[1] === ":") return cleaned.slice(0, 3);
  return cleaned.slice(0, index);
}

/// 是否為網路路徑（UNC `\\host\...`、`smb://...`、`sftp://...`）
export function isNetworkPath(path: string): boolean {
  const trimmed = path.trimStart();
  const lower = trimmed.toLowerCase();
  return (
    trimmed.startsWith("\\\\") ||
    trimmed.startsWith("//") ||
    lower.startsWith("smb://") ||
    lower.startsWith("sftp://")
  );
}

/// 網路路徑的根（UNC 取 `\\host\share` 或 `\\host`；磁碟路徑取 `C:`；URL 取 scheme://authority）
export function networkRoot(path: string): string {
  const trimmed = path.trim();
  if (trimmed.startsWith("\\\\") || trimmed.startsWith("//")) {
    const normalized = trimmed.replace(/\//g, "\\").replace(/\\+$/, "");
    const parts = normalized.slice(2).split("\\").filter(Boolean);
    if (parts.length === 0) return normalized;
    if (parts.length === 1) return `\\\\${parts[0]}`;
    return `\\\\${parts[0]}\\${parts[1]}`;
  }
  const sftp = /^(sftp:\/\/[^/]+)/i.exec(trimmed);
  if (sftp) return `${sftp[1]}/`;
  const smb = /^(smb:\/\/[^/]+)/i.exec(trimmed);
  if (smb) return smb[1];
  const drive = /^([A-Za-z]:)/.exec(trimmed);
  return drive ? drive[1].toUpperCase() : "";
}

/// 判斷 path 是否等於 root 或位於 root 之下（Windows 路徑不分大小寫）
export function isPathUnder(path: string, root: string): boolean {
  if (!path || !root) return false;
  const p = path.replace(/[\\/]+$/, "").toLowerCase();
  const r = root.replace(/[\\/]+$/, "").toLowerCase();
  if (!p || !r) return false;
  if (p === r) return true;
  const sep = path.includes("\\") || root.includes("\\") ? "\\" : "/";
  return p.startsWith(r.endsWith(sep) ? r : r + sep);
}

export function splitPath(path: string): { name: string; path: string }[] {
  if (!path) return [];
  const segments: { name: string; path: string }[] = [];
  if (/^sftp:\/\//i.test(path)) {
    const rest = path.slice("sftp://".length);
    const slash = rest.indexOf("/");
    const authority = slash === -1 ? rest : rest.slice(0, slash);
    const root = `sftp://${authority}`;
    segments.push({ name: authority, path: `${root}/` });
    let current = root;
    const parts = (slash === -1 ? "" : rest.slice(slash + 1)).split("/").filter(Boolean);
    for (const part of parts) {
      current = `${current}/${part}`;
      segments.push({ name: part, path: current });
    }
    return segments;
  }
  const isWindows = /^[A-Za-z]:[\\/]/.test(path) || path.startsWith("\\\\");
  if (isWindows) {
    if (path.startsWith("\\\\")) {
      segments.push({ name: "網路", path: "\\\\" });
    }
    const normalized = path.replace(/\//g, "\\");
    const parts = normalized.split("\\").filter((p) => p.length > 0);
    let current = "";
    for (let i = 0; i < parts.length; i++) {
      const part = parts[i];
      if (i === 0) {
        if (path.startsWith("\\\\")) {
          current = `\\\\${part}`;
        } else {
          current = part.endsWith(":") ? `${part}\\` : part;
        }
      } else {
        current = current.endsWith("\\") ? `${current}${part}` : `${current}\\${part}`;
      }
      segments.push({ name: part, path: current });
    }
    return segments;
  }
  const parts = path.split("/").filter((p) => p.length > 0);
  let current = "";
  segments.push({ name: "/", path: "/" });
  for (const part of parts) {
    current = `${current}/${part}`;
    segments.push({ name: part, path: current });
  }
  return segments;
}

export function samePath(a: string, b: string): boolean {
  if (!a || !b) return false;
  const na = a.replace(/[\\/]+$/, "");
  const nb = b.replace(/[\\/]+$/, "");
  return na === nb;
}

export function typeLabel(entry: Pick<DirEntryInfo, "isDir" | "extension">): string {
  if (entry.isDir) return "folder";
  return entry.extension ? entry.extension.toUpperCase() : "file";
}

export function sortEntries(
  entries: DirEntryInfo[],
  key: SortKey,
  dir: SortDir,
  locale: string
): DirEntryInfo[] {
  const factor = dir === "asc" ? 1 : -1;
  const collator = new Intl.Collator(locale, { numeric: true, sensitivity: "base" });
  const list = [...entries];
  list.sort((a, b) => {
    if (a.isDir !== b.isDir) return a.isDir ? -1 : 1;
    let diff = 0;
    switch (key) {
      case "dir":
        diff = collator.compare(dirname(a.path), dirname(b.path));
        break;
      case "size":
        diff = a.size - b.size;
        break;
      case "modified":
        diff = (a.modified ?? 0) - (b.modified ?? 0);
        break;
      case "type": {
        const ta = (a.isDir ? "" : a.extension ?? "") || "";
        const tb = (b.isDir ? "" : b.extension ?? "") || "";
        diff = ta.localeCompare(tb);
        break;
      }
      case "name":
      default:
        diff = collator.compare(a.name, b.name);
        break;
    }
    if (diff === 0) diff = collator.compare(a.name, b.name);
    return diff * factor;
  });
  return list;
}

export function joinPath(dir: string, name: string): string {
  if (!dir) return name;
  const sep = dir.includes("\\") && !dir.includes("/") ? "\\" : "/";
  if (dir.endsWith("/") || dir.endsWith("\\")) return `${dir}${name}`;
  return `${dir}${sep}${name}`;
}

export const PREVIEW_IMAGE_EXTS = [
  "png", "jpg", "jpeg", "gif", "webp", "bmp", "heic", "heif", "tiff", "tif", "avif",
];
export const PREVIEW_TEXT_EXTS = [
  "txt", "md", "markdown", "json", "toml", "yaml", "yml", "js", "mjs", "cjs", "ts", "tsx",
  "jsx", "svelte", "rs", "py", "html", "htm", "css", "scss", "less", "xml", "csv", "tsv",
  "sh", "zsh", "bash", "log", "ini", "conf", "cfg", "env", "c", "h", "cpp", "hpp", "cc",
  "java", "go", "rb", "php", "sql", "svg", "lock", "gitignore", "dockerfile", "vue",
];

export const PREVIEW_DOC_EXTS = ["pdf", "docx", "xlsx", "xls", "xlsm", "ods", "pptx"];

export const PREVIEW_VIDEO_EXTS = ["mp4", "webm", "mov", "m4v", "ogv", "mkv"];

export const PREVIEW_AUDIO_EXTS = ["mp3", "wav", "flac", "m4a", "aac", "ogg", "oga", "opus", "aiff", "aif"];

export function isPreviewableEntry(
  entry: Pick<DirEntryInfo, "isDir" | "extension"> | null | undefined
): boolean {
  if (!entry || entry.isDir) return false;
  const ext = (entry.extension ?? "").toLowerCase();
  if (!ext) return false;
  return (
    PREVIEW_IMAGE_EXTS.includes(ext) ||
    PREVIEW_VIDEO_EXTS.includes(ext) ||
    PREVIEW_AUDIO_EXTS.includes(ext) ||
    PREVIEW_TEXT_EXTS.includes(ext) ||
    PREVIEW_DOC_EXTS.includes(ext)
  );
}

const PACKAGE_EXTS = new Set([
  "app", "photoslibrary", "photolibrary", "musiclibrary", "tvlibrary", "aplibrary",
  "imovielibrary", "theater", "fcpbundle", "logicx", "band", "bundle", "framework",
  "plugin", "kext", "prefpane", "qlgenerator", "saver", "service", "workflow",
  "rtfd", "pages", "numbers", "keynote", "xcodeproj", "xcworkspace", "playground",
  "tmbundle", "mdimporter", "spanel", "action", "osax", "scptd", "xpc",
]);

function suffixFromName(name: string): string {
  const idx = name.lastIndexOf(".");
  if (idx <= 0 || idx === name.length - 1) return "";
  return name.slice(idx + 1).toLowerCase();
}

/// macOS 套件（bundle）：本質是資料夾，但應交給系統開啟（例如 .photoslibrary 開相片 App、.app 啟動程式）
export function isPackageEntry(
  entry: Pick<DirEntryInfo, "isDir" | "extension" | "name"> | null | undefined
): boolean {
  if (!entry || !entry.isDir) return false;
  // 後端對資料夾不填 extension，因此以名稱判斷套件副檔名
  const ext = (entry.extension || suffixFromName(entry.name)).toLowerCase();
  if (!ext) return false;
  return PACKAGE_EXTS.has(ext);
}

/// 虛擬遠端路徑（SFTP／SMB URL／WebDAV／電腦檢視）：本機啟動器無法開啟，
/// 不可把 scheme 字串當本機路徑送出（可能誤開同名本機路徑）。
/// UNC（\\server\share）是真實路徑，不在此列；Unix 的 // 也是本機路徑。
export function isVirtualRemotePath(path: string): boolean {
  // 單斜線／反斜線變體（sftp:/host）也算，避免偽裝成本機相對路徑
  return /^(?:sftp|smb|webdav|computer):[/\\]{1,2}/i.test(path.trim());
}

/// 空白處右鍵「開啟方式」的對象：目前目錄。
/// 虛擬遠端目錄回傳 null（選單隱藏此項）；其餘回傳目錄型 target，
/// 供與資料夾右鍵共用同一套子選單產生邏輯。
export function blankOpenWithTarget(path: string): DirEntryInfo | null {
  if (!path.trim() || isVirtualRemotePath(path)) return null;
  return {
    name: basename(path) || path,
    path,
    isDir: true,
    isSymlink: false,
    isHidden: false,
    size: 0,
    modified: null,
    extension: null,
  };
}
