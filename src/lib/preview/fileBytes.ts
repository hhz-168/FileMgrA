import { convertFileSrc } from "@tauri-apps/api/core";
import { api } from "$lib/api";
import { isNetworkPath } from "$lib/utils";

export type DocKind = "pdf" | "docx" | "xlsx" | "pptx";

export const DOC_KINDS: readonly DocKind[] = ["pdf", "docx", "xlsx", "pptx"];

export function isDocKind(kind: string | undefined | null): kind is DocKind {
  return !!kind && (DOC_KINDS as readonly string[]).includes(kind);
}

export function docKindForExt(ext: string | undefined | null): DocKind | null {
  switch ((ext ?? "").toLowerCase()) {
    case "pdf":
      return "pdf";
    case "docx":
      return "docx";
    case "xlsx":
    case "xlsm":
    case "xls":
    case "ods":
      return "xlsx";
    case "pptx":
      return "pptx";
    default:
      return null;
  }
}

/// 本機 Office 檔超過此大小時先顯示按鈕，按下才載入
export const LOCAL_AUTO_OFFICE_MAX = 10 * 1024 * 1024;

/// 需要使用者確認才載入的原因；null 表示可直接載入（含超過預覽上限、交由 DocumentPreview 顯示過大提示）
export function docLoadGate(
  path: string,
  kind: DocKind,
  size: number
): "remote" | "large" | null {
  if (size > maxBytesFor(kind)) return null;
  if (/^sftp:\/\//i.test(path)) return "remote";
  if (kind !== "pdf" && size > LOCAL_AUTO_OFFICE_MAX) return "large";
  return null;
}

/// Office 檔是 zip，必須整份讀完才能解析；PDF 走分段讀取，不受此限制
export const MAX_OFFICE_BYTES = 50 * 1024 * 1024;

/// docx-preview 只能在主執行緒整份解析與渲染，上限壓低以免凍結主視窗
export const MAX_DOCX_BYTES = 15 * 1024 * 1024;

export function maxBytesFor(kind: DocKind): number {
  if (kind === "pdf") return Number.POSITIVE_INFINITY;
  return kind === "docx" ? MAX_DOCX_BYTES : MAX_OFFICE_BYTES;
}

/// 遠端每批小一點，讓主視窗的目錄列表等請求能穿插進同一條連線
export function chunkSizeFor(path: string): number {
  return isNetworkPath(path) ? 1024 * 1024 : 2 * 1024 * 1024;
}

/// WebView 可原生解碼的圖片格式
const DIRECT_IMAGE_EXTS = new Set(["png", "jpg", "jpeg", "gif", "webp", "bmp", "avif"]);

/// WebView 可原生播放的影片格式
const DIRECT_VIDEO_EXTS = new Set(["mp4", "webm", "mov", "m4v", "ogv", "mkv"]);

/// WebView 可原生播放的音樂格式
const DIRECT_AUDIO_EXTS = new Set(["mp3", "wav", "flac", "m4a", "aac", "ogg", "oga", "opus", "aiff", "aif"]);

/// 本機常見圖片直接走 asset 協定讓 WebView 解碼，省去 IPC 傳輸與後端重新編碼時間
export function directImageUrl(path: string, ext: string | null | undefined): string | null {
  const lower = (ext ?? "").toLowerCase();
  if (!DIRECT_IMAGE_EXTS.has(lower)) return null;
  if (isNetworkPath(path) || /^[a-z][a-z0-9+.-]*:\/\//i.test(path)) return null;
  try {
    return convertFileSrc(path);
  } catch {
    return null;
  }
}

/// 本機常見影片直接走 asset 協定交由 WebView <video> 串流播放
export function directVideoUrl(path: string, ext: string | null | undefined): string | null {
  const lower = (ext ?? "").toLowerCase();
  if (!DIRECT_VIDEO_EXTS.has(lower)) return null;
  if (isNetworkPath(path) || /^[a-z][a-z0-9+.-]*:\/\//i.test(path)) return null;
  try {
    return convertFileSrc(path);
  } catch {
    return null;
  }
}

/// 本機常見音樂直接走 asset 協定交由 WebView <audio> 串流播放
export function directAudioUrl(path: string, ext: string | null | undefined): string | null {
  const lower = (ext ?? "").toLowerCase();
  if (!DIRECT_AUDIO_EXTS.has(lower)) return null;
  if (isNetworkPath(path) || /^[a-z][a-z0-9+.-]*:\/\//i.test(path)) return null;
  try {
    return convertFileSrc(path);
  } catch {
    return null;
  }
}

export function imageExtFromPath(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(dot + 1).toLowerCase() : "";
}

/// 先讓瀏覽器完成解碼再切換畫面，避免圖片出現時空白閃一下；回傳是否解碼成功
export function preloadImage(url: string, signal?: AbortSignal): Promise<boolean> {
  return new Promise((resolve) => {
    if (signal?.aborted) {
      resolve(false);
      return;
    }
    const img = new Image();
    let settled = false;
    const done = (ok: boolean) => {
      if (settled) return;
      settled = true;
      img.onload = null;
      img.onerror = null;
      signal?.removeEventListener("abort", onAbort);
      resolve(ok);
    };
    const onAbort = () => {
      img.src = "";
      done(false);
    };
    signal?.addEventListener("abort", onAbort, { once: true });
    img.onload = () => done(true);
    img.onerror = () => done(false);
    img.src = url;
    void img.decode?.().then(
      () => done(true),
      () => {
        if (img.complete && img.naturalWidth === 0) done(false);
      }
    );
  });
}

export class PreviewAborted extends Error {
  constructor() {
    super("aborted");
    this.name = "PreviewAborted";
  }
}

function yieldToMain(): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, 0));
}

export async function readRange(path: string, offset: number, length: number): Promise<Uint8Array> {
  const buffer = await api.readFileRange(path, offset, length);
  return new Uint8Array(buffer);
}

/// 分批讀取整個檔案，每批之間讓出主執行緒
export async function readFileInChunks(
  path: string,
  size: number,
  options: { signal: AbortSignal; onProgress?: (loaded: number) => void }
): Promise<Uint8Array<ArrayBuffer>> {
  const chunkSize = chunkSizeFor(path);
  const out = new Uint8Array(new ArrayBuffer(size));
  let offset = 0;
  while (offset < size) {
    if (options.signal.aborted) throw new PreviewAborted();
    const chunk = await readRange(path, offset, Math.min(chunkSize, size - offset));
    if (options.signal.aborted) throw new PreviewAborted();
    if (chunk.length === 0) break;
    out.set(chunk, offset);
    offset += chunk.length;
    options.onProgress?.(offset);
    await yieldToMain();
  }
  return offset === size ? out : out.slice(0, offset);
}
