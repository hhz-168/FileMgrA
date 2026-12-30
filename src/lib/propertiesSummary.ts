import type { FileInfo } from "./types";

export type MixedBoolean = boolean | "mixed";

export function mixedBoolean(values: boolean[]): MixedBoolean {
  if (values.length === 0) return false;
  const first = values[0];
  return values.every((value) => value === first) ? first : "mixed";
}

export function dateRange(
  items: FileInfo[],
  field: "created" | "modified" | "accessed"
): { earliest: number; latest: number } | null {
  const values = items
    .map((item) => item[field])
    .filter((value): value is number => value != null);
  if (values.length === 0) return null;
  return { earliest: Math.min(...values), latest: Math.max(...values) };
}

export function propertyTypeKeys(items: FileInfo[]): string[] {
  const keys = new Set<string>();
  for (const item of items) {
    if (item.isDir) keys.add("folder");
    else if (item.extension) keys.add(`ext:${item.extension.toUpperCase()}`);
    else keys.add("file");
  }
  return [...keys].sort((a, b) => {
    if (a === "folder") return -1;
    if (b === "folder") return 1;
    return a.localeCompare(b);
  });
}

export function commonMode(items: FileInfo[]): string | null | "mixed" {
  const modes = items.map((item) => item.mode ?? null);
  if (modes.every((mode) => mode == null)) return null;
  const first = modes[0];
  return modes.every((mode) => mode === first) ? first : "mixed";
}
