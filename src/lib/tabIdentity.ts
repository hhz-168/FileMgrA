export interface TabIdentity {
  id: string;
}

export interface PaneTabIdentity<T extends TabIdentity> {
  tabs: T[];
}

/// Svelte $state 會在讀取時包上 proxy；建立 tab 後若拿 raw 物件直接改狀態，
/// UI 不會收到更新。載入前一律換回 panes 裡的同 id tab（reactive proxy）。
export function resolveReactiveTab<T extends TabIdentity>(
  panes: PaneTabIdentity<T>[],
  tab: T
): T {
  for (const pane of panes) {
    const found = pane.tabs.find((item) => item.id === tab.id);
    if (found) return found;
  }
  return tab;
}
