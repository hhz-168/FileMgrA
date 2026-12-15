import type { DirEntryInfo, SortDir, SortKey } from "./types";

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

export function splitPath(path: string): { name: string; path: string }[] {
  if (!path) return [];
  const segments: { name: string; path: string }[] = [];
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
        current = part.endsWith(":") ? `${part}\\` : part;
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
