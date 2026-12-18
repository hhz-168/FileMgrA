/// <reference lib="webworker" />
import * as XLSX from "xlsx";

export type XlsxRequest =
  | { id: number; type: "open"; buffer: ArrayBuffer }
  | { id: number; type: "page"; sheet: string; start: number; count: number; maxCols: number };

export type XlsxSheetInfo = { name: string; rows: number; cols: number };

export type XlsxResponse =
  | { id: number; ok: true; type: "open"; sheets: XlsxSheetInfo[] }
  | { id: number; ok: true; type: "page"; rows: string[][]; startRow: number; startCol: number }
  | { id: number; ok: false; error: string };

let workbook: XLSX.WorkBook | null = null;

function sheetRange(sheet: XLSX.WorkSheet | undefined): XLSX.Range | null {
  const ref = sheet?.["!ref"];
  return ref ? XLSX.utils.decode_range(ref) : null;
}

self.onmessage = (event: MessageEvent<XlsxRequest>) => {
  const msg = event.data;
  try {
    if (msg.type === "open") {
      workbook = XLSX.read(new Uint8Array(msg.buffer), { type: "array", dense: true });
      const sheets = workbook.SheetNames.map((name) => {
        const range = sheetRange(workbook?.Sheets[name]);
        return {
          name,
          rows: range ? range.e.r - range.s.r + 1 : 0,
          cols: range ? range.e.c - range.s.c + 1 : 0,
        };
      });
      self.postMessage({ id: msg.id, ok: true, type: "open", sheets } satisfies XlsxResponse);
      return;
    }

    const sheet = workbook?.Sheets[msg.sheet];
    const range = sheetRange(sheet);
    if (!sheet || !range) {
      self.postMessage({
        id: msg.id,
        ok: true,
        type: "page",
        rows: [],
        startRow: 0,
        startCol: 0,
      } satisfies XlsxResponse);
      return;
    }
    const startRow = range.s.r + msg.start;
    const endRow = Math.min(range.e.r, startRow + msg.count - 1);
    const endCol = Math.min(range.e.c, range.s.c + msg.maxCols - 1);
    const raw = XLSX.utils.sheet_to_json<unknown[]>(sheet, {
      header: 1,
      defval: "",
      blankrows: true,
      raw: false,
      range: { s: { r: startRow, c: range.s.c }, e: { r: endRow, c: endCol } },
    });
    const width = endCol - range.s.c + 1;
    const rows = raw.map((row) => {
      const cells = Array.isArray(row) ? row : [];
      const out = new Array<string>(width).fill("");
      for (let i = 0; i < Math.min(width, cells.length); i++) {
        const cell = cells[i];
        out[i] = cell == null ? "" : String(cell);
      }
      return out;
    });
    self.postMessage({
      id: msg.id,
      ok: true,
      type: "page",
      rows,
      startRow,
      startCol: range.s.c,
    } satisfies XlsxResponse);
  } catch (err) {
    self.postMessage({
      id: msg.id,
      ok: false,
      error: err instanceof Error ? err.message : String(err),
    } satisfies XlsxResponse);
  }
};
