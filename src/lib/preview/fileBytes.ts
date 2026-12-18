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
