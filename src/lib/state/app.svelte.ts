import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { locale, t as tStore } from "svelte-i18n";
import { get } from "svelte/store";
import { writeText } from "@tauri-apps/plugin-clipboard-manager";
import { api, isPhoneMode, toAppError } from "$lib/api";
import { resolveReactiveTab } from "$lib/tabIdentity";
import { DirListingData } from "$lib/types";
import {
  SUPPORTED_LOCALES,
  ensureLocaleLoaded,
  setupI18n,
  translateError,
  type TranslationValues,
} from "$lib/i18n";
import type {
  AppError,
  ClipboardInspection,
  ClipboardState,
  ColumnKey,
  ColumnWidths,
  ConflictInfo,
  ConflictPolicy,
  DialogState,
  DirEntryInfo,
  DirListing,
  DiskSpace,
  DriveInfo,
  Failure,
  FileInfo,
  Launcher,
  LauncherInput,
  LayoutPreset,
  LayoutSizing,
  ListFields,
  MenuItem,
  NetworkLocation,
  NetworkLocationInput,
  OpProgress,
  OpResult,
  Pane,
  PaneTab,
  RenameState,
  SearchBatch,
  SearchDone,
  SftpAuthMethod,
  SftpLoginResult,
  SortDir,
  SortKey,
  SystemDirs,
  ThemeId,
  Toast,
  UndoAction,
  ViewMode,
  Operation,
  SnapshotPane,
  SnapshotTab,
  WorkspaceSnapshot,
} from "$lib/types";
import {
  COMPUTER_PATH,
  basename,
  blankOpenWithTarget,
  dirname,
  isComputerPath,
  isNetworkPath,
  isPackageEntry,
  isPathUnder,
  isWindowsOs,
  networkRoot,
  sortEntries,
  windowsDriveLetter,
} from "$lib/utils";
import { resolveShellCopyOnSelect } from "$lib/terminalRightClick";

const t = (key: string, values?: TranslationValues): string => {
  const fn = get(tStore);
  return fn(key, values ? { values } : undefined);
};

/// 將 `user@host[:port]` 正規化為快取鍵（移除預設埠 22、統一小寫）
function normalizeSftpAuthority(authority: string): string {
  let auth = authority.trim().replace(/\/+$/, "");
  if (auth.endsWith(":") && auth.indexOf(":") === auth.lastIndexOf(":")) {
    auth = auth.slice(0, -1);
  }
  const at = auth.lastIndexOf("@");
  const user = at >= 0 ? auth.slice(0, at) : "";
  const hostPort = at >= 0 ? auth.slice(at + 1) : auth;
  let host = hostPort;
  let port = "";
  if (hostPort.startsWith("[")) {
    const end = hostPort.indexOf("]");
    if (end > 0) {
      host = hostPort.slice(0, end + 1);
      const suffix = hostPort.slice(end + 1);
      if (suffix.startsWith(":")) port = suffix.slice(1);
    }
  } else {
    const colon = hostPort.lastIndexOf(":");
    if (colon > 0) {
      host = hostPort.slice(0, colon);
      port = hostPort.slice(colon + 1);
    }
  }
  if (port === "22") port = "";
  const out = `${user ? `${user}@` : ""}${host.toLowerCase()}${port ? `:${port}` : ""}`;
  return out.toLowerCase();
}

function sftpAuthorityOf(path: string): string | null {
  const match = /^sftp:\/\/([^/]+)/i.exec(path.trim());
  return match ? normalizeSftpAuthority(match[1]) : null;
}

/// 從網路位置取出正規化的 `user@host[:port]` 快取鍵
function sftpCacheKey(location: NetworkLocation): string {
  let rest = location.address.trim();
  const scheme = /^(?:sftp|scp|ssh):\/\//i.exec(rest);
  if (scheme) {
    rest = rest.slice(scheme[0].length);
  } else {
    rest = rest.replace(/^\/+/, "");
  }
  let authority = rest.split("/")[0] ?? "";
  if (authority.endsWith(":") && authority.indexOf(":") === authority.lastIndexOf(":")) {
    authority = authority.slice(0, -1);
  }
  if (!authority.includes("@") && location.username?.trim()) {
    authority = `${location.username.trim()}@${authority}`;
  }
  return normalizeSftpAuthority(authority);
}

function sftpAddressUsername(address: string): string | null {
  const addr = address.trim();
  const scheme = /^(?:sftp|scp|ssh):\/\//i.exec(addr);
  const rest = scheme ? addr.slice(scheme[0].length) : addr.replace(/^\/+/, "");
  const authority = rest.split("/")[0] ?? "";
  const at = authority.lastIndexOf("@");
  return at > 0 ? authority.slice(0, at) : null;
}

function sftpLoginUsername(location: NetworkLocation): string {
  return sftpAddressUsername(location.address) ?? location.username?.trim() ?? "";
}

/// 將使用者名稱寫入 SFTP 位址（保留協定、主機、埠號與路徑）
function withSftpUsername(location: NetworkLocation, username: string): NetworkLocation {
  const clean = username.trim();
  if (!clean) return { ...location, username: null };
  const addr = location.address.trim();
  const scheme = /^(?:sftp|scp|ssh):\/\//i.exec(addr);
  const rest = scheme ? addr.slice(scheme[0].length) : addr.replace(/^\/+/, "");
  const slash = rest.indexOf("/");
  const authority = slash >= 0 ? rest.slice(0, slash) : rest;
  const pathPart = slash >= 0 ? rest.slice(slash) : "";
  const at = authority.lastIndexOf("@");
  const hostPart = at >= 0 ? authority.slice(at + 1) : authority;
  const prefix = scheme ? scheme[0] : "";
  return {
    ...location,
    address: `${prefix}${clean}@${hostPart}${pathPart}`,
    username: clean,
  };
}

type PromptValue = string | null;

function sftpAuthMethodOf(location: NetworkLocation): SftpAuthMethod {
  if (location.authMethod === "key" || location.authMethod === "password") {
    return location.authMethod;
  }
  return location.keyPath?.trim() ? "key" : "password";
}

let idCounter = 0;
function newId(prefix: string): string {
  idCounter += 1;
  return `${prefix}-${Date.now().toString(36)}-${idCounter}`;
}

function isMac(): boolean {
  if (typeof navigator === "undefined") return false;
  return /Mac|iPhone|iPad/i.test(navigator.platform || navigator.userAgent);
}

function isWindows(): boolean {
  return isWindowsOs();
}

/// 是否支援 POSIX 權限變更：SFTP／SCP 一律支援（含 Windows 連遠端），
/// 本機則僅限 Linux／macOS 等 Unix 平台。
export function supportsPosixPermissions(path: string): boolean {
  if (/^sftp:\/\//i.test(path.trim())) return true;
  return !isWindows();
}

export function modKeyLabel(): string {
  return isMac() ? "⌘" : "Ctrl+";
}

function layoutCount(layout: LayoutPreset): number {
  switch (layout) {
    case "1":
      return 1;
    case "2v":
    case "2h":
      return 2;
    case "3v":
      return 3;
    default:
      return 4;
  }
}

export const ALL_LAYOUTS: LayoutPreset[] = ["1", "2v", "2h", "3v", "4v", "4grid"];

/// 重新啟動時每個窗格最多還原的分頁數，避免異常設定造成啟動負擔
const MAX_RESTORED_TABS_PER_PANE = 24;
/// 每個分頁最多還原的瀏覽歷史長度
const MAX_RESTORED_TAB_HISTORY = 200;
/// 快照數量上限，避免設定檔無限膨脹
const MAX_SNAPSHOTS = 500;
export const MAX_SNAPSHOT_NAME_LENGTH = 80;

/// 驗證並正規化設定檔／快照裡的單一分頁；格式不符回傳 null
function normalizeSnapshotTab(raw: unknown): SnapshotTab | null {
  const rawPath =
    typeof raw === "string"
      ? raw
      : raw &&
          typeof raw === "object" &&
          typeof (raw as { path?: unknown }).path === "string"
        ? (raw as { path: string }).path
        : "";
  if (!rawPath.trim()) return null;
  const data =
    raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const searchQuery =
    typeof data.searchQuery === "string" && data.searchQuery.trim()
      ? data.searchQuery
      : null;
  const sortKey: SortKey =
    data.sortKey === "size" ||
    data.sortKey === "modified" ||
    data.sortKey === "type" ||
    (data.sortKey === "dir" && searchQuery)
      ? data.sortKey
      : "name";
  const sortDir: SortDir = data.sortDir === "desc" ? "desc" : "asc";
  let history: string[] = [];
  let historyIndex = -1;
  if (Array.isArray(data.history)) {
    const rawHistory = (data.history as unknown[]).filter(
      (item): item is string => typeof item === "string" && item.trim().length > 0
    );
    const offset = Math.max(0, rawHistory.length - MAX_RESTORED_TAB_HISTORY);
    const fullHistory = rawHistory.slice(offset);
    const rawIndex =
      typeof data.historyIndex === "number" && Number.isFinite(data.historyIndex)
        ? Math.trunc(data.historyIndex) - offset
        : -1;
    if (
      fullHistory.length > 0 &&
      rawIndex >= 0 &&
      rawIndex < fullHistory.length &&
      fullHistory[rawIndex] === rawPath
    ) {
      history = fullHistory;
      historyIndex = rawIndex;
    }
  }
  return {
    path: rawPath,
    sortKey,
    sortDir,
    history,
    historyIndex,
    filter: typeof data.filter === "string" ? data.filter : (searchQuery ?? ""),
    searchQuery,
  };
}

/// 驗證並正規化快照的四個窗格（不足補空窗格，超過截斷）
function normalizeSnapshotPanes(raw: unknown): SnapshotPane[] {
  const rawPanes = Array.isArray(raw) ? raw.slice(0, 4) : [];
  const panes: SnapshotPane[] = rawPanes.map((rawPane) => {
    const rawTabs =
      rawPane &&
      typeof rawPane === "object" &&
      Array.isArray((rawPane as { tabs?: unknown }).tabs)
        ? (rawPane as { tabs: unknown[] }).tabs
        : [];
    const tabs = rawTabs
      .map((rawTab) => normalizeSnapshotTab(rawTab))
      .filter((tab): tab is SnapshotTab => tab !== null)
      .slice(0, MAX_RESTORED_TABS_PER_PANE);
    const rawActive =
      rawPane &&
      typeof rawPane === "object" &&
      typeof (rawPane as { activeIndex?: unknown }).activeIndex === "number" &&
      Number.isFinite((rawPane as { activeIndex: number }).activeIndex)
        ? Math.trunc((rawPane as { activeIndex: number }).activeIndex)
        : 0;
    return {
      activeIndex: tabs.length === 0 ? 0 : Math.max(0, Math.min(tabs.length - 1, rawActive)),
      tabs,
    };
  });
  while (panes.length < 4) panes.push({ activeIndex: 0, tabs: [] });
  return panes;
}

function cloneLayoutSizing(
  source: Record<string, LayoutSizing>
): Record<string, LayoutSizing> {
  const out: Record<string, LayoutSizing> = {};
  for (const [key, value] of Object.entries(source)) {
    out[key] = { cols: [...value.cols], rows: [...value.rows] };
  }
  return out;
}

/// 驗證並正規化設定檔裡的單一快照；格式不符回傳 null
function normalizeSnapshot(raw: unknown): WorkspaceSnapshot | null {
  if (!raw || typeof raw !== "object") return null;
  const data = raw as Record<string, unknown>;
  const id = typeof data.id === "string" ? data.id.trim() : "";
  const name =
    typeof data.name === "string"
      ? data.name.trim().slice(0, MAX_SNAPSHOT_NAME_LENGTH)
      : "";
  if (!id || !name) return null;
  const panes = normalizeSnapshotPanes(data.panes);
  if (!panes.some((pane) => pane.tabs.length > 0)) return null;
  const timestamp = (value: unknown): number =>
    typeof value === "number" && Number.isFinite(value) && value > 0
      ? value
      : Date.now();
  const rawSizes =
    data.layoutSizing && typeof data.layoutSizing === "object"
      ? (data.layoutSizing as Record<string, unknown>)
      : {};
  const layoutSizing: Record<string, LayoutSizing> = {};
  for (const layout of ALL_LAYOUTS) {
    layoutSizing[layout] = normalizeSizing(rawSizes[layout], layout);
  }
  return {
    id,
    name,
    createdAt: timestamp(data.createdAt),
    updatedAt: timestamp(data.updatedAt),
    layout: ALL_LAYOUTS.includes(data.layout as LayoutPreset)
      ? (data.layout as LayoutPreset)
      : "1",
    activePane:
      typeof data.activePane === "number" && Number.isFinite(data.activePane)
        ? Math.max(0, Math.trunc(data.activePane))
        : 0,
    viewMode: data.viewMode === "grid" ? "grid" : "list",
    showHidden: data.showHidden === true,
    sidebarOpen: data.sidebarOpen !== false,
    sidebarWidth:
      typeof data.sidebarWidth === "number" && Number.isFinite(data.sidebarWidth)
        ? Math.max(160, Math.min(520, Math.round(data.sidebarWidth)))
        : 228,
    layoutSizing,
    panes,
  };
}

function normalizeSnapshots(raw: unknown): WorkspaceSnapshot[] {
  if (!Array.isArray(raw)) return [];
  const seen = new Set<string>();
  const out: WorkspaceSnapshot[] = [];
  for (const item of raw) {
    const snapshot = normalizeSnapshot(item);
    if (!snapshot || seen.has(snapshot.id)) continue;
    seen.add(snapshot.id);
    out.push(snapshot);
    if (out.length >= MAX_SNAPSHOTS) break;
  }
  return out;
}

/// 一般目錄檢視可勾選的欄位（"dir" 為進階搜尋限定，不在此清單）
export const ALL_COLUMNS: ColumnKey[] = ["name", "size", "modified", "type"];

/// 所有需要記住欄寬的欄位（包含進階搜尋限定的 "dir"）
export const ALL_WIDTH_COLUMNS: ColumnKey[] = ["name", "dir", "size", "modified", "type"];

export const COLUMN_MIN_WIDTH: Record<ColumnKey, number> = {
  name: 120,
  dir: 80,
  size: 56,
  modified: 72,
  type: 56,
};

export const COLUMN_MAX_WIDTH = 1024;

export const DEFAULT_COLUMN_WIDTHS: ColumnWidths = {
  name: 280,
  dir: 220,
  size: 96,
  modified: 150,
  type: 96,
};

const EMPTY_ENTRIES: DirEntryInfo[] = [];

/// 網路路徑載入/掛載的等待上限；逾時後前端先轉為離線狀態，避免 UI 停住
const NETWORK_LOAD_TIMEOUT_MS = 7000;
/// 背景探測離線網路位置的上限
const NETWORK_PROBE_TIMEOUT_MS = 4000;
/// 離線網路位置的自動重新探測間隔
const NETWORK_RECOVERY_INTERVAL_MS = 15000;

export type NetworkStatus = "connecting" | "connected" | "offline";

function withTimeout<T>(
  promise: Promise<T>,
  ms: number,
  makeError: () => unknown
): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | null = null;
  const timeout = new Promise<never>((_, reject) => {
    timer = setTimeout(() => reject(makeError()), ms);
  });
  return Promise.race([promise, timeout]).finally(() => {
    if (timer) clearTimeout(timer);
  });
}

export function defaultLayoutSizing(layout: LayoutPreset): LayoutSizing {
  switch (layout) {
    case "2v":
      return { cols: [0.5, 0.5], rows: [1] };
    case "2h":
      return { cols: [1], rows: [0.5, 0.5] };
    case "3v":
      return { cols: [1 / 3, 1 / 3, 1 / 3], rows: [1] };
    case "4v":
      return { cols: [0.25, 0.25, 0.25, 0.25], rows: [1] };
    case "4grid":
      return { cols: [0.5, 0.5], rows: [0.5, 0.5] };
    default:
      return { cols: [1], rows: [1] };
  }
}

function normalizeSizing(value: unknown, layout: LayoutPreset): LayoutSizing {
  const def = defaultLayoutSizing(layout);
  if (!value || typeof value !== "object") return def;
  const raw = value as { cols?: unknown; rows?: unknown };
  const read = (arr: unknown, expected: number): number[] | null => {
    if (!Array.isArray(arr) || arr.length !== expected) return null;
    const nums = arr.map((item) => Number(item));
    if (nums.some((num) => !Number.isFinite(num) || num <= 0)) return null;
    const sum = nums.reduce((a, b) => a + b, 0);
    return nums.map((num) => num / sum);
  };
  return {
    cols: read(raw.cols, def.cols.length) ?? def.cols,
    rows: read(raw.rows, def.rows.length) ?? def.rows,
  };
}

function defaultKeyForExtension(ext: string | null | undefined): string {
  const clean = (ext ?? "").toLowerCase();
  return clean || "__noext__";
}

type LoadOpts = {
  history?: "push" | "none" | "initial";
  silent?: boolean;
  keepSelection?: boolean;
};

function sameListing(a: DirListing, b: DirListing): boolean {
  if (a.path !== b.path || a.parent !== b.parent || a.truncated !== b.truncated) return false;
  if (a.entries.length !== b.entries.length) return false;
  for (let i = 0; i < a.entries.length; i++) {
    const x = a.entries[i];
    const y = b.entries[i];
    if (
      x.path !== y.path ||
      x.name !== y.name ||
      x.isDir !== y.isDir ||
      x.isSymlink !== y.isSymlink ||
      x.isHidden !== y.isHidden ||
      x.size !== y.size ||
      x.modified !== y.modified ||
      x.extension !== y.extension
    ) {
      return false;
    }
  }
  return true;
}

class AppState {
  ready = $state(false);
  /** desktop = Tauri 桌面版；phone = 手機瀏覽器分享模式（單窗格、鎖定根目錄） */
  mode = $state<"desktop" | "phone">(isPhoneMode ? "phone" : "desktop");
  phoneRootName = $state("");
  locale = $state("zh-TW");
  layout = $state<LayoutPreset>("1");
  panes = $state<Pane[]>([]);
  activePaneId = $state("pane-1");
  showHidden = $state(false);
  sidebarOpen = $state(true);
  sidebarWidth = $state(228);
  sidebarCollapsed = $state<Record<string, boolean>>({});
  viewMode = $state<ViewMode>("list");
  theme = $state<ThemeId>("system");
  visibleColumns = $state<ColumnKey[]>(["name", "size", "modified"]);
  columnWidths = $state<ColumnWidths>({ ...DEFAULT_COLUMN_WIDTHS });
  autoPreview = $state(true);
  /** 視覺特效（毛玻璃模糊／圖示光暈等）：預設關，效能優先 */
  visualEffects = $state(false);
  /// 浮動預覽面板大小；height 為 null 時佔滿可用高度
  previewPanelSize = $state<{ width: number; height: number | null }>({ width: 380, height: null });
  layoutSizing = $state<Record<string, LayoutSizing>>({});
  openWithDefaults = $state<Record<string, string>>({});
  renaming = $state<RenameState | null>(null);
  undoStack = $state<UndoAction[]>([]);
  dragActive = $state(false);
  dragHoverDir = $state<string | null>(null);
  /** 內部 pointer 拖曳目前懸停的終端機 pane id（放開時插入路徑） */
  dragHoverTerminalId = $state<string | null>(null);
  dragGhost = $state<{
    x: number;
    y: number;
    label: string;
    mode: "copy" | "move" | "none";
  } | null>(null);
  /** 目前懸停目標的預設動作（同磁碟 → move，否則 copy；解析中為 null），由後端判斷 */
  dragDefaultKind = $state<"copy" | "move" | null>(null);
  externalDropDir = $state<string | null>(null);
  /** 系統外部拖曳（Explorer/Finder）目前懸停的終端機 pane id */
  externalDropTerminalId = $state<string | null>(null);
  systemDirs = $state<SystemDirs | null>(null);
  drives = $state<DriveInfo[]>([]);
  launchers = $state<Launcher[]>([]);
  snapshots = $state<WorkspaceSnapshot[]>([]);
  shellPanelOpen = $state(false);
  shellPanelHeight = $state(280);
  /** 終端機預設 shell profile id（null = 後端偵測的第一個） */
  shellDefaultProfile = $state<string | null>(null);
  /** 終端機選取自動複製（PuTTY 式，預設關；右鍵複製/貼上為預設行為） */
  shellCopyOnSelect = $state(false);
  /** 舊版預設開啟的 copy-on-select 已一次性遷移為關閉 */
  shellCopyOnSelectDefaultOffV1 = $state(true);
  private shellCopyOnSelectMigrationPending = false;
  shellFontSize = $state(13);
  /** 右鍵「在終端機中開啟」請求：ShellPanel 監聽後在 panel 新增分頁 */
  shellOpenRequest = $state<{ dir: string; seq: number } | null>(null);
  private shellOpenSeq = 0;
  /** 拖放路徑到指定終端機 pane：ShellPanel 監聽後插入輸入（不執行） */
  shellDropRequest = $state<{ paneId: string; paths: string[]; seq: number } | null>(null);
  private shellDropSeq = 0;
  networkLocations = $state<NetworkLocation[]>([]);
  mountedNetworks = $state<Record<string, string>>({});
  networkStatus = $state<Record<string, NetworkStatus>>({});
  offlineNetRoots = $state<Record<string, true>>({});
  /// SFTP 登入密碼只暫存在記憶體中（不寫入設定檔）
  private sessionPasswords: Record<string, string> = {};
  /// 於登入視窗輸入的 SFTP 使用者名稱（依網路位置 id 暫存，不寫入設定檔）
  private sessionSftpUsernames: Record<string, string> = {};
  /// 直接以網址列輸入 SFTP 時，於本次工作階段沿用的驗證設定
  private sessionSftpSettings: Record<
    string,
    { authMethod: SftpAuthMethod; keyPath: string; rememberPassword: boolean }
  > = {};
  clipboard = $state<ClipboardState | null>(null);
  toasts = $state<Toast[]>([]);
  operations = $state<Operation[]>([]);
  diskSpace = $state<DiskSpace | null>(null);
  dialog = $state<DialogState | null>(null);
  contextMenu = $state<{ x: number; y: number; items: MenuItem[] } | null>(null);
  editingAddress = $state(false);
  editingPaneId = $state<string | null>(null);
  addressDraft = $state("");

  // 非響應式內部狀態
  dragPaths: string[] = [];
  dragSourcePaneId: string | null = null;
  dragTab: { paneId: string; tabId: string } | null = null;
  private undoing = false;
  private entriesCache = new WeakMap<object, Map<string, DirEntryInfo[]>>();
  private searchCache = new WeakMap<object, Map<string, DirEntryInfo[]>>();
  private listingInFlight = new Map<string, Promise<DirListing>>();
  watchedPaths = new Set<string>();
  private unlisteners: UnlistenFn[] = [];
  private saveTimer: ReturnType<typeof setTimeout> | null = null;
  private diskTimer: ReturnType<typeof setTimeout> | null = null;
  private networkRecoveryTimer: ReturnType<typeof setTimeout> | null = null;
  private networkProbeInFlight = false;
  private toastSeq = 0;
  private refreshTimers = new Map<string, ReturnType<typeof setTimeout>>();
  private confirmResolver: ((value: boolean) => void) | null = null;
  private promptResolver: ((value: PromptValue) => void) | null = null;
  private sftpLoginResolver: ((value: SftpLoginResult | null) => void) | null = null;
  private conflictResolver: ((value: ConflictPolicy | null) => void) | null = null;

  // ---------- 啟動 ----------
  async init() {
    if (this.ready) return;
    if (this.mode === "phone") return this.initPhone();
    setupI18n();

    let saved: Record<string, unknown> = {};
    try {
      saved = (await api.loadSettings()) ?? {};
    } catch {
      saved = {};
    }

    if (typeof saved.locale === "string") {
      await this.changeLocale(saved.locale, false);
    }
    if (typeof saved.layout === "string") {
      const layouts: LayoutPreset[] = ["1", "2v", "2h", "3v", "4v", "4grid"];
      if (layouts.includes(saved.layout as LayoutPreset)) {
        this.layout = saved.layout as LayoutPreset;
      }
    }
    if (typeof saved.showHidden === "boolean") this.showHidden = saved.showHidden;
    if (typeof saved.theme === "string" && THEME_IDS.includes(saved.theme as ThemeId)) {
      this.theme = saved.theme as ThemeId;
    }
    // Visual effects toggle is hidden; always default off (ignore any saved true).
    this.visualEffects = false;
    this.applyTheme();
    this.applyVisualEffects();
    this.watchSystemTheme();
    if (typeof saved.sidebarOpen === "boolean") this.sidebarOpen = saved.sidebarOpen;
    if (typeof saved.sidebarWidth === "number") {
      this.sidebarWidth = Math.max(160, Math.min(520, Math.round(saved.sidebarWidth)));
    }
    if (saved.sidebarCollapsed && typeof saved.sidebarCollapsed === "object") {
      const raw = saved.sidebarCollapsed as Record<string, unknown>;
      const next: Record<string, boolean> = {};
      for (const key of ["places", "drives", "network"]) {
        if (raw[key] === true) next[key] = true;
      }
      this.sidebarCollapsed = next;
    }
    if (saved.viewMode === "list" || saved.viewMode === "grid") {
      this.viewMode = saved.viewMode;
    }
    if (Array.isArray(saved.visibleColumns)) {
      const wanted = new Set(
        (saved.visibleColumns as unknown[]).filter((item): item is ColumnKey =>
          typeof item === "string" && ALL_COLUMNS.includes(item as ColumnKey)
        )
      );
      wanted.add("name");
      this.visibleColumns = ALL_COLUMNS.filter((col) => wanted.has(col));
    }
    if (saved.columnWidths && typeof saved.columnWidths === "object") {
      const rawWidths = saved.columnWidths as Record<string, unknown>;
      const widths: ColumnWidths = { ...DEFAULT_COLUMN_WIDTHS };
      for (const key of ALL_WIDTH_COLUMNS) {
        const value = Number(rawWidths[key]);
        if (Number.isFinite(value) && value > 0) {
          widths[key] = Math.max(COLUMN_MIN_WIDTH[key], Math.min(COLUMN_MAX_WIDTH, value));
        }
      }
      this.columnWidths = widths;
    }
    if (typeof saved.autoPreview === "boolean") this.autoPreview = saved.autoPreview;
    const panel = saved.previewPanelSize as { width?: unknown; height?: unknown } | undefined;
    const finiteSize = (value: unknown, min: number): number | null =>
      typeof value === "number" && Number.isFinite(value)
        ? Math.max(min, Math.round(value))
        : null;
    const panelWidth = finiteSize(panel?.width, 260);
    if (panel && typeof panel === "object" && panelWidth !== null) {
      this.previewPanelSize = {
        width: panelWidth,
        height: finiteSize(panel.height, 200),
      };
    }
    const savedSizes =
      saved.layoutSizing && typeof saved.layoutSizing === "object"
        ? (saved.layoutSizing as Record<string, unknown>)
        : {};
    const sizing: Record<string, LayoutSizing> = {};
    for (const layout of ALL_LAYOUTS) {
      sizing[layout] = normalizeSizing(savedSizes[layout], layout);
    }
    this.layoutSizing = sizing;
    if (saved.openWithDefaults && typeof saved.openWithDefaults === "object") {
      const clean: Record<string, string> = {};
      for (const [key, value] of Object.entries(
        saved.openWithDefaults as Record<string, unknown>
      )) {
        if (typeof value === "string" && value) clean[key] = value;
      }
      this.openWithDefaults = clean;
    }
    const savedPaths = Array.isArray(saved.panePaths)
      ? (saved.panePaths as unknown[]).map((p) => (typeof p === "string" ? p : ""))
      : [];

    let home = "";
    try {
      const [dirs, drives] = await Promise.all([api.getSystemDirs(), api.listDrives()]);
      this.systemDirs = dirs;
      this.drives = drives;
      home = dirs.home;
    } catch (err) {
      try {
        home = await api.homeDir();
      } catch {
        home = "/";
      }
    }
    if (!home) home = "/";

    this.snapshots = normalizeSnapshots(saved.snapshots);
    if (typeof saved.shellPanelOpen === "boolean") this.shellPanelOpen = saved.shellPanelOpen;
    if (typeof saved.shellPanelHeight === "number" && Number.isFinite(saved.shellPanelHeight)) {
      this.shellPanelHeight = Math.max(120, Math.min(900, Math.round(saved.shellPanelHeight)));
    }
    if (typeof saved.shellDefaultProfile === "string" && saved.shellDefaultProfile) {
      this.shellDefaultProfile = saved.shellDefaultProfile;
    }
    const copyOnSelect = resolveShellCopyOnSelect(
      saved.shellCopyOnSelect,
      saved.shellCopyOnSelectDefaultOffV1
    );
    this.shellCopyOnSelect = copyOnSelect.enabled;
    this.shellCopyOnSelectDefaultOffV1 = true;
    this.shellCopyOnSelectMigrationPending = copyOnSelect.migrationPending;
    if (typeof saved.shellFontSize === "number" && Number.isFinite(saved.shellFontSize)) {
      this.shellFontSize = Math.max(8, Math.min(32, Math.round(saved.shellFontSize)));
    }
    this.panes = this.buildPanes(normalizeSnapshotPanes(saved.panes), savedPaths, home);
    const visibleCount = layoutCount(this.layout);
    const savedActivePane =
      typeof saved.activePane === "number" && Number.isFinite(saved.activePane)
        ? Math.trunc(saved.activePane)
        : 0;
    this.activePaneId = `pane-${Math.max(0, Math.min(visibleCount - 1, savedActivePane)) + 1}`;

    const [launchers, networks] = await Promise.all([
      api.listLaunchers().catch(() => [] as Launcher[]),
      api.listNetworkLocations().catch(() => [] as NetworkLocation[]),
    ]);
    this.launchers = launchers;
    this.networkLocations = networks;

    await this.listenEvents();
    this.ready = true;
    if (this.shellCopyOnSelectMigrationPending) {
      this.shellCopyOnSelectMigrationPending = false;
      this.saveSoon();
    }

    await Promise.all(this.visiblePanes().map((pane) => this.ensurePaneLoaded(pane)));
    this.syncWatchers();
    this.updateDiskSpace();
  }

  /// 手機分享模式：單 pane 單 tab、根目錄為相對路徑 ""，不碰桌面設定/監控/終端機。
  private async initPhone() {
    setupI18n();
    this.layout = "1";
    this.sidebarOpen = false;
    this.showHidden = false;
    this.visibleColumns = ["name", "size"];
    this.columnWidths = { ...this.columnWidths, name: 230, size: 84 };
    this.viewMode = "list";
    this.theme = "system";
    this.applyTheme();
    this.watchSystemTheme();
    try {
      const session = await api.phoneSession();
      this.phoneRootName = session.rootName;
      if (session.locale) await this.changeLocale(session.locale, false);
    } catch {
      this.phoneRootName = "";
    }
    const tab = this.createTab("");
    this.panes = [{ id: "pane-1", tabs: [tab], activeTabId: tab.id }];
    this.activePaneId = "pane-1";
    this.ready = true;
    // 必須用 panes 裡的 reactive tab 載入；raw tab 的 loading/listing
    // 變更繞過 $state proxy，手機端會永遠停在「載入中」。
    await this.loadTab(resolveReactiveTab(this.panes, tab), "", {
      history: "initial",
    });
  }

  private async listenEvents() {
    // 關閉視窗前把防抖中尚未寫入的設定落地，避免遺失最近變更
    const win = getCurrentWindow();
    this.unlisteners.push(
      await win.onCloseRequested(async (event) => {
        if (!this.saveTimer) return;
        event.preventDefault();
        clearTimeout(this.saveTimer);
        this.saveTimer = null;
        await this.saveNow();
        await win.destroy();
      })
    );
    this.unlisteners.push(
      await listen<OpProgress>("op-progress", (event) => {
        const progress = event.payload;
        const op = this.operations.find((item) => item.opId === progress.opId);
        if (!op) return;
        op.current = progress.current;
        op.total = progress.total;
        op.currentFile = progress.currentFile;
        op.bytesDone = progress.bytesDone;
        op.bytesTotal = progress.bytesTotal;
      })
    );
    this.unlisteners.push(
      await listen<{ path: string }>("dir-changed", (event) => {
        this.onDirChanged(event.payload.path);
      })
    );
    this.unlisteners.push(
      await listen<SearchBatch>("search-batch", (event) => {
        const search = this.findSearch(event.payload.searchId);
        if (!search) return;
        search.results.push(...event.payload.entries);
      })
    );
    this.unlisteners.push(
      await listen<SearchDone>("search-done", (event) => {
        const search = this.findSearch(event.payload.searchId);
        if (!search) return;
        search.running = false;
        search.done = true;
        search.total = event.payload.total;
        search.cancelled = event.payload.cancelled;
        if (event.payload.error) search.error = event.payload.error;
      })
    );
    try {
      this.unlisteners.push(
        await getCurrentWebview().onDragDropEvent((event) => {
          if (event.payload.type === "leave") {
            this.externalDropDir = null;
            this.externalDropTerminalId = null;
            return;
          }
          const scale = window.devicePixelRatio || 1;
          const x = event.payload.position.x / scale;
          const y = event.payload.position.y / scale;
          const element = document.elementFromPoint(x, y);
          const terminalHolder = element?.closest(
            "[data-terminal-drop-id]"
          ) as HTMLElement | null;
          const terminalId = terminalHolder?.dataset.terminalDropId || "";
          const holder = element?.closest("[data-drop-dir]") as HTMLElement | null;
          const dest = terminalId ? "" : holder?.dataset.dropDir || "";
          if (event.payload.type === "drop") {
            this.externalDropDir = null;
            this.externalDropTerminalId = null;
            if (terminalId && event.payload.paths.length > 0) {
              this.requestShellDrop(terminalId, event.payload.paths);
              return;
            }
            const target = dest || this.getActiveTab()?.path || "";
            if (target && event.payload.paths.length > 0) {
              void this.importDropped(event.payload.paths, target);
            }
            return;
          }
          this.externalDropTerminalId = terminalId || null;
          this.externalDropDir = dest || null;
        })
      );
    } catch {
      // 某些環境不支援 webview 拖放事件，忽略即可
    }
  }

  createTab(path: string): PaneTab {
    return {
      id: newId("tab"),
      path,
      address: path,
      listing: null,
      loading: false,
      error: null,
      selection: [],
      focusPath: null,
      anchorPath: null,
      sortKey: "name",
      sortDir: "asc",
      history: [],
      historyIndex: -1,
      filter: "",
      search: null,
      loadSeq: 0,
      pendingNetworkPath: null,
      pendingSearchQuery: null,
    };
  }

  /// 由正規化後的窗格資料建立四個窗格（啟動還原與快照還原共用）。
  /// 空窗格以 fallbackPaths 對應位置或 home 補一個分頁。
  private buildPanes(
    snapshotPanes: SnapshotPane[],
    fallbackPaths: string[],
    home: string
  ): Pane[] {
    return Array.from({ length: 4 }, (_, index) => {
      const snapshotPane = snapshotPanes[index];
      const tabs: PaneTab[] = (snapshotPane?.tabs ?? []).map((snapshotTab) => {
        const tab = this.createTab(snapshotTab.path);
        tab.sortKey = snapshotTab.sortKey;
        tab.sortDir = snapshotTab.sortDir;
        tab.history = [...snapshotTab.history];
        tab.historyIndex = snapshotTab.historyIndex;
        tab.filter = snapshotTab.filter;
        tab.pendingSearchQuery = snapshotTab.searchQuery;
        return tab;
      });
      if (tabs.length === 0) {
        tabs.push(this.createTab(fallbackPaths[index] || home));
      }
      const activeIndex = Math.max(
        0,
        Math.min(tabs.length - 1, snapshotPane?.activeIndex ?? 0)
      );
      return { id: `pane-${index + 1}`, tabs, activeTabId: tabs[activeIndex].id };
    });
  }

  // ---------- 存取輔助 ----------
  getPane(paneId: string): Pane | undefined {
    return this.panes.find((pane) => pane.id === paneId);
  }

  getActivePane(): Pane | undefined {
    return this.getPane(this.activePaneId) ?? this.panes[0];
  }

  getActiveTab(paneId?: string): PaneTab | undefined {
    return this.getActiveTabByPane(this.getPane(paneId ?? this.activePaneId));
  }

  getActiveTabByPane(pane: Pane | undefined): PaneTab | undefined {
    if (!pane) return undefined;
    return pane.tabs.find((tab) => tab.id === pane.activeTabId) ?? pane.tabs[0];
  }

  visiblePanes(): Pane[] {
    return this.panes.slice(0, layoutCount(this.layout));
  }

  isPaneVisible(paneId: string): boolean {
    return this.visiblePanes().some((pane) => pane.id === paneId);
  }

  private findTab(tabId: string): { pane: Pane; tab: PaneTab } | null {
    for (const pane of this.panes) {
      const tab = pane.tabs.find((item) => item.id === tabId);
      if (tab) return { pane, tab };
    }
    return null;
  }

  private findSearch(searchId: string) {
    for (const pane of this.panes) {
      for (const tab of pane.tabs) {
        if (tab.search?.id === searchId) return tab.search;
      }
    }
    return null;
  }

  /// Windows 磁碟顯示名稱：`Windows (C:)`、`新增磁碟區 (D:)`；其它平台維持原名
  driveLabel(drive: DriveInfo): string {
    const letter = windowsDriveLetter(drive.path);
    if (!letter) return drive.name || drive.path;
    const label = drive.name.trim() || t("sidebar.localDisk");
    return `${label} (${letter}:)`;
  }

  driveLabelForRootPath(path: string): string | null {
    const letter = windowsDriveLetter(path);
    if (!letter) return null;
    const drive = this.drives.find((item) => windowsDriveLetter(item.path) === letter);
    return drive ? this.driveLabel(drive) : `${letter}:`;
  }

  private async ensurePaneLoaded(pane: Pane) {
    const tab = this.getActiveTabByPane(pane);
    if (!tab) return;
    if (!tab.listing && !tab.loading) {
      await this.loadTab(tab, tab.path, {
        history: tab.history.length > 0 ? "none" : "initial",
      });
    }
    // 快照還原的分頁若原本在進階搜尋，首次載入後重新搜尋一次
    if (tab.pendingSearchQuery && tab.listing && !tab.search) {
      const query = tab.pendingSearchQuery;
      tab.pendingSearchQuery = null;
      await this.startSearch(tab, query);
    }
  }

  // ---------- 目錄載入與導航 ----------
  async loadTab(tab: PaneTab, path: string, opts: LoadOpts = {}): Promise<boolean> {
    // 防呆：呼叫端若傳入 createTab 的 raw 物件，換回 panes 中的 reactive proxy。
    tab = resolveReactiveTab(this.panes, tab);
    // 手機相對路徑的目錄名可能有前後空白，不能 trim。
    let target = this.mode === "phone" ? path : path.trim();
    if (!target && this.mode !== "phone") return false;
    const seq = ++tab.loadSeq;
    if (isComputerPath(target)) {
      if (!opts.silent) tab.loading = true;
      tab.error = null;
      tab.pendingNetworkPath = null;
      tab.pendingPath = null;
      let drives = this.drives;
      try {
        drives = await api.listDrives();
        this.drives = drives;
      } catch {
        // 沿用既有磁碟清單
      }
      if (seq !== tab.loadSeq) return false;
      const listing: DirListing = new DirListingData({
        path: COMPUTER_PATH,
        parent: null,
        entries: [...drives]
          .sort((a, b) => a.path.localeCompare(b.path))
          .map((drive) => ({
            name: this.driveLabel(drive),
            path: drive.path,
            isDir: true,
            isSymlink: false,
            isHidden: false,
            size: drive.totalSpace,
            modified: null,
            extension: null,
          })),
        truncated: false,
      });
      this.commitListing(tab, listing, opts);
      return true;
    }
    const isNet = this.mode !== "phone" && isNetworkPath(target);
    // 網路位置即使靜默重新整理也要顯示「正在連線」狀態；尚無 listing 時
    // （首次載入/錯誤後重試）也要顯示載入中，不能看起來像空目錄。
    if (!opts.silent || isNet || !tab.listing) tab.loading = true;
    tab.error = null;
    tab.pendingNetworkPath = isNet ? target : null;
    tab.pendingPath = opts.silent && tab.listing ? null : target;
    const directSftpAuth = sftpAuthorityOf(target);
    if (directSftpAuth && !(directSftpAuth in this.sessionPasswords)) {
      // 直接以網址列輸入 sftp:// 位址：先詢問帳號密碼（密碼可留空改用 SSH 金鑰）
      const mounted = await this.mountNetwork(
        {
          id: `sftp-direct:${directSftpAuth}`,
          name: directSftpAuth,
          kind: "sftp",
          address: target,
          username: null,
        },
        false
      );
      if (seq !== tab.loadSeq) return false;
      if (!mounted) {
        tab.loading = false;
        tab.pendingNetworkPath = null;
        tab.pendingPath = null;
        return false;
      }
      target = mounted;
      tab.pendingNetworkPath = isNet ? target : null;
      if (!opts.silent) tab.pendingPath = target;
    }
    const perfT0 = performance.now();
    try {
      let listing: DirListing;
      try {
        listing = await this.requestListing(target, isNet);
      } catch (err) {
        const appErr = toAppError(err);
        const authority = sftpAuthorityOf(target);
        const needsAuth =
          authority !== null &&
          (appErr.code === "AUTH_REQUIRED" || appErr.code === "AUTH_FAILED");
        if (!needsAuth) throw err;
        if (seq !== tab.loadSeq) return false;
        // 直接輸入 sftp:// 位址時，若金鑰或暫存密碼失效則重新處理登入
        const mounted = await this.mountNetwork(
          {
            id: `sftp-direct:${authority}`,
            name: authority,
            kind: "sftp",
            address: target,
            username: null,
          },
          false
        );
        if (!mounted) {
          if (seq === tab.loadSeq) {
            tab.loading = false;
            tab.pendingNetworkPath = null;
            tab.pendingPath = null;
          }
          return false;
        }
        if (seq !== tab.loadSeq) return false;
        target = mounted;
        tab.pendingNetworkPath = isNet ? target : null;
        if (!opts.silent) tab.pendingPath = target;
        listing = await this.requestListing(target, isNet);
      }
      if (seq !== tab.loadSeq) return false;
      tab.pendingNetworkPath = null;
      tab.pendingPath = null;
      if (isNet) this.markNetworkReachable(listing.path);
      const perfT1 = performance.now();
      this.commitListing(tab, listing, opts);
      if (listing.entries.length > 1000) {
        void api.perfLog(
          "loadTab " + target + " entries=" + listing.entries.length +
            " fetch=" + Math.round(perfT1 - perfT0) + "ms commit=" +
            Math.round(performance.now() - perfT1) + "ms"
        );
      }
      return true;
    } catch (err) {
      if (seq !== tab.loadSeq) return false;
      tab.loading = false;
      tab.pendingNetworkPath = null;
      tab.pendingPath = null;
      if (isNet) {
        // 網路失效：保留 tab.listing（上次內容），只標記離線狀態並顯示橫幅
        tab.error = {
          code: "NETWORK_OFFLINE",
          message: toAppError(err).message,
          params: { path: target },
        };
        this.markNetworkOffline(target);
      } else {
        tab.error = toAppError(err);
      }
      return false;
    }
  }

  /// 套用已載入的清單：更新路徑、選取、歷史與側邊欄監控
  private commitListing(tab: PaneTab, listing: DirListing, opts: LoadOpts) {
    // 靜默重載（watcher）若內容沒變，保留舊 listing 物件：
    // 換新物件會讓 entry identity 全變，連帶預覽 effect 反覆重跑（一直重整）。
    if (opts.silent && tab.listing && sameListing(tab.listing, listing)) {
      tab.loading = false;
      tab.pendingPath = null;
      return;
    }
    tab.listing = listing;
    tab.path = listing.path;
    tab.address = listing.path;
    tab.loading = false;
    tab.pendingPath = null;
    if (!opts.silent) {
      tab.search = null;
      this.normalizeSortOutsideSearch(tab);
    }
    if (!opts.keepSelection) {
      tab.selection = [];
      tab.focusPath = null;
      tab.anchorPath = null;
    } else {
      const valid = new Set(listing.entries.map((entry) => entry.path));
      tab.selection = tab.selection.filter((p) => valid.has(p));
      if (tab.focusPath && !valid.has(tab.focusPath)) tab.focusPath = null;
      if (tab.anchorPath && !valid.has(tab.anchorPath)) tab.anchorPath = null;
    }
    if (!opts.silent) tab.filter = "";
    const mode = opts.history ?? "push";
    if (mode === "initial" || tab.history.length === 0) {
      tab.history = [listing.path];
      tab.historyIndex = 0;
    } else if (mode === "push") {
      const current = tab.history[tab.historyIndex];
      if (current !== listing.path) {
        tab.history = tab.history.slice(0, tab.historyIndex + 1);
        tab.history.push(listing.path);
        tab.historyIndex = tab.history.length - 1;
      }
    }
    if (!opts.silent) this.onTabChanged();
  }

  private requestListing(target: string, isNet: boolean): Promise<DirListing> {
    // 同路徑多窗格/多分頁同時載入（watcher 重載、啟動還原）共用一次
    // list_dir：3 萬檔目錄每次 fetch 含 4.5MB IPC，重複 fetch 是純浪費。
    const fields = this.neededFields();
    const key = `${target}|${fields.size ? 1 : 0}${fields.modified ? 1 : 0}`;
    let request = this.listingInFlight.get(key);
    if (!request) {
      request = api.listDir(target, fields).finally(() => {
        if (this.listingInFlight.get(key) === request) {
          this.listingInFlight.delete(key);
        }
      });
      this.listingInFlight.set(key, request);
    }
    return isNet
      ? withTimeout(request, NETWORK_LOAD_TIMEOUT_MS, () => ({
          code: "NETWORK_OFFLINE",
          message: `network location timed out: ${target}`,
          params: { path: target },
        }))
      : request;
  }

  async navigate(tab: PaneTab, path: string) {
    if (this.mode === "phone") {
      // 手機模式只能在分享根目錄內的相對路徑移動。
      const clean = path.replace(/^\/+|\/+$/g, "");
      // 反斜線在 Unix 是合法檔名字元，交由後端依平台判定。
      if (clean.split("/").some((part) => part === "..")) return;
      const ok = await this.loadTab(tab, clean, { history: "push" });
      void ok;
      return;
    }
    this.editingAddress = false;
    const ok = await this.loadTab(tab, path, { history: "push" });
    if (ok) {
      this.syncWatchers();
      this.updateDiskSpace();
    }
  }

  async reloadTab(tab: PaneTab) {
    await this.loadTab(tab, tab.path, {
      history: "none",
      silent: true,
      keepSelection: true,
    });
  }

  async refreshTab(tab: PaneTab) {
    await this.reloadTab(tab);
    this.updateDiskSpace();
  }

  async goHistory(tab: PaneTab, delta: number) {
    const nextIndex = tab.historyIndex + delta;
    if (nextIndex < 0 || nextIndex >= tab.history.length) return;
    const target = tab.history[nextIndex];
    const prevIndex = tab.historyIndex;
    tab.historyIndex = nextIndex;
    const ok = await this.loadTab(tab, target, { history: "none" });
    if (!ok) {
      tab.historyIndex = prevIndex;
      return;
    }
    this.syncWatchers();
    this.updateDiskSpace();
  }

  goUp(tab: PaneTab) {
    if (this.mode === "phone") {
      const parent = tab.listing?.parent;
      if (parent !== null && parent !== undefined) void this.navigate(tab, parent);
      return;
    }
    const parent = tab.listing?.parent;
    if (parent) {
      void this.navigate(tab, parent);
      return;
    }
    // Windows 磁碟根目錄的上一層是「電腦」
    if (isWindows() && windowsDriveLetter(tab.path)) {
      void this.navigate(tab, COMPUTER_PATH);
    }
  }

  submitAddress() {
    const pane = this.getPane(this.editingPaneId ?? this.activePaneId) ?? this.getActivePane();
    const tab = this.getActiveTabByPane(pane);
    const draft = this.addressDraft.trim();
    this.editingAddress = false;
    this.editingPaneId = null;
    if (tab && draft && draft !== tab.path) {
      void this.navigate(tab, draft);
    } else if (tab) {
      this.addressDraft = tab.address;
    }
  }

  startEditAddress(paneId?: string) {
    const pane = paneId ? this.getPane(paneId) : this.getActivePane();
    const tab = this.getActiveTabByPane(pane);
    if (!pane || !tab) return;
    if (this.activePaneId !== pane.id) {
      this.activePaneId = pane.id;
      this.updateDiskSpace();
    }
    this.addressDraft = tab.address;
    this.editingPaneId = pane.id;
    this.editingAddress = true;
  }

  // ---------- 顯示與排序 ----------
  getDisplayEntries(tab: PaneTab): DirEntryInfo[] {
    if (tab.search) {
      const results = tab.search.results;
      const key = `search|${results.length}|${tab.sortKey}|${tab.sortDir}|${this.locale}`;
      let cache = this.searchCache.get(results);
      const hit = cache?.get(key);
      if (hit) return hit;
      const sorted = sortEntries(results, tab.sortKey, tab.sortDir, this.locale);
      if (!cache) {
        cache = new Map();
        this.searchCache.set(results, cache);
      }
      if (cache.size > 8) cache.clear();
      cache.set(key, sorted);
      return sorted;
    }
    return this.getEntries(tab);
  }

  /// 目前應顯示的欄位。進階搜尋（含子目錄）會在「名稱」後多出唯讀的「目錄」欄。
  getDisplayColumns(tab: PaneTab | undefined): ColumnKey[] {
    if (!tab?.search) return this.visibleColumns;
    const columns: ColumnKey[] = [];
    for (const col of this.visibleColumns) {
      columns.push(col);
      if (col === "name") columns.push("dir");
    }
    if (columns.length === 0) return ["name", "dir"];
    return columns;
  }

  getEntries(tab: PaneTab): DirEntryInfo[] {
    const listing = tab.listing;
    if (!listing) return EMPTY_ENTRIES;
    const query = tab.filter.trim().toLowerCase();
    const key = `${this.showHidden ? 1 : 0}|${query}|${tab.sortKey}|${tab.sortDir}|${this.locale}`;
    let cache = this.entriesCache.get(listing);
    const hit = cache?.get(key);
    if (hit) return hit;
    const perfT0 = performance.now();
    let entries = listing.entries;
    if (!this.showHidden) entries = entries.filter((entry) => !entry.isHidden);
    if (query) {
      entries = entries.filter((entry) => entry.name.toLowerCase().includes(query));
    }
    let result = sortEntries(entries, tab.sortKey, tab.sortDir, this.locale);
    // 「電腦」檢視依磁碟機代號排序（C、D…），避免受磁碟區名稱語系影響
    if (isDriveList(tab) && tab.sortKey === "name") {
      const factor = tab.sortDir === "asc" ? 1 : -1;
      result = [...result].sort((a, b) => a.path.localeCompare(b.path) * factor);
    }
    if (listing.entries.length > 1000) {
      void api.perfLog(
        "getEntries entries=" + listing.entries.length + " filter+sort=" +
          Math.round(performance.now() - perfT0) + "ms"
      );
    }
    if (!cache) {
      cache = new Map();
      this.entriesCache.set(listing, cache);
    }
    if (cache.size > 16) cache.clear();
    cache.set(key, result);
    return result;
  }

  toggleSort(tab: PaneTab, key: ColumnKey) {
    if (tab.sortKey === key) {
      tab.sortDir = (tab.sortDir === "asc" ? "desc" : "asc") as SortDir;
    } else {
      tab.sortKey = key;
      tab.sortDir = key === "modified" || key === "size" ? "desc" : "asc";
    }
    this.saveSoon();
  }

  /// 透過選單指定排序欄位：已在該欄位時維持目前方向，切換欄位時採用該欄位的預設方向
  setSortKey(tab: PaneTab, key: ColumnKey) {
    if (tab.sortKey === key) return;
    tab.sortKey = key;
    tab.sortDir = key === "modified" || key === "size" ? "desc" : "asc";
    this.saveSoon();
  }

  setSortDir(tab: PaneTab, dir: SortDir) {
    if (tab.sortDir === dir) return;
    tab.sortDir = dir;
    this.saveSoon();
  }

  toggleSortDirection(tab: PaneTab) {
    tab.sortDir = (tab.sortDir === "asc" ? "desc" : "asc") as SortDir;
    this.saveSoon();
  }

  private sortFieldLabel(key: ColumnKey): string {
    switch (key) {
      case "dir":
        return t("list.dir");
      case "size":
        return t("list.size");
      case "modified":
        return t("list.modified");
      case "type":
        return t("list.type");
      default:
        return t("list.name");
    }
  }

  setFilter(tab: PaneTab, value: string) {
    // 進階搜尋中若修改了關鍵字，回到「只篩選目前目錄」模式
    if (tab.search && value !== tab.search.query) {
      if (tab.search.running) void api.cancelSearch(tab.search.id).catch(() => {});
      tab.search = null;
      this.normalizeSortOutsideSearch(tab);
    }
    tab.filter = value;
  }

  /// 「目錄」排序欄只在進階搜尋結果中有意義；離開搜尋後回到依名稱排序，避免排序狀態隱形
  private normalizeSortOutsideSearch(tab: PaneTab) {
    if (!tab.search && tab.sortKey === "dir") {
      tab.sortKey = "name";
      tab.sortDir = "asc";
    }
  }

  // ---------- 選取 ----------
  activatePane(paneId: string) {
    if (this.mode === "phone") {
      this.activePaneId = paneId;
      return;
    }
    if (this.activePaneId !== paneId) {
      if (this.editingAddress) this.setEditingAddress(false);
      this.activePaneId = paneId;
      this.updateDiskSpace();
      this.saveSoon();
    }
  }

  selectEntry(
    paneId: string,
    tab: PaneTab,
    entry: DirEntryInfo,
    ev?: { ctrlKey?: boolean; metaKey?: boolean; shiftKey?: boolean }
  ) {
    this.activatePane(paneId);
    const multi = Boolean(ev?.ctrlKey || ev?.metaKey);
    const range = Boolean(ev?.shiftKey);
    const entries = this.getDisplayEntries(tab);

    if (range && tab.anchorPath) {
      const anchorIndex = entries.findIndex((item) => item.path === tab.anchorPath);
      const targetIndex = entries.findIndex((item) => item.path === entry.path);
      if (anchorIndex !== -1 && targetIndex !== -1) {
        const [low, high] = anchorIndex < targetIndex ? [anchorIndex, targetIndex] : [targetIndex, anchorIndex];
        tab.selection = entries.slice(low, high + 1).map((item) => item.path);
        tab.focusPath = entry.path;
        return;
      }
    }

    if (multi) {
      const set = new Set(tab.selection);
      if (set.has(entry.path)) {
        set.delete(entry.path);
        if (tab.focusPath === entry.path) {
          tab.focusPath = [...set][0] ?? null;
        }
      } else {
        set.add(entry.path);
        tab.focusPath = entry.path;
      }
      tab.selection = [...set];
      tab.anchorPath = set.size > 0 ? entry.path : null;
      return;
    }

    tab.selection = [entry.path];
    tab.focusPath = entry.path;
    tab.anchorPath = entry.path;
  }

  clearSelection(paneId: string, tab: PaneTab) {
    this.activatePane(paneId);
    tab.selection = [];
    tab.focusPath = null;
    tab.anchorPath = null;
  }

  selectAll(paneId?: string) {
    const pane = this.getPane(paneId ?? this.activePaneId);
    const tab = this.getActiveTabByPane(pane);
    if (!tab) return;
    const entries = this.getDisplayEntries(tab);
    tab.selection = entries.map((entry) => entry.path);
    tab.focusPath = tab.focusPath ?? entries[0]?.path ?? null;
    tab.anchorPath = tab.anchorPath ?? entries[0]?.path ?? null;
  }

  async moveFocus(paneId: string, tab: PaneTab, delta: number) {
    const entries = this.getDisplayEntries(tab);
    if (entries.length === 0) return;
    this.activatePane(paneId);
    let index = entries.findIndex((entry) => entry.path === tab.focusPath);
    if (index === -1) index = delta > 0 ? 0 : entries.length - 1;
    else index = Math.max(0, Math.min(entries.length - 1, index + delta));
    const entry = entries[index];
    tab.selection = [entry.path];
    tab.focusPath = entry.path;
    tab.anchorPath = entry.path;
  }

  focusEdge(paneId: string, tab: PaneTab, edge: "start" | "end") {
    const entries = this.getDisplayEntries(tab);
    if (entries.length === 0) return;
    this.activatePane(paneId);
    const entry = edge === "start" ? entries[0] : entries[entries.length - 1];
    tab.selection = [entry.path];
    tab.focusPath = entry.path;
    tab.anchorPath = entry.path;
  }

  focusPath(paneId: string, tab: PaneTab, path: string) {
    const entries = this.getDisplayEntries(tab);
    if (!entries.some((entry) => entry.path === path)) return;
    this.activatePane(paneId);
    tab.selection = [path];
    tab.focusPath = path;
    tab.anchorPath = path;
  }

  getActionTargets(paneId?: string): { pane: Pane; tab: PaneTab; entries: DirEntryInfo[] } | null {
    const pane = this.getPane(paneId ?? this.activePaneId);
    const tab = this.getActiveTabByPane(pane);
    if (!pane || !tab) return null;
    const entries = this.getDisplayEntries(tab);
    const selected = tab.selection.length > 0 ? tab.selection : tab.focusPath ? [tab.focusPath] : [];
    const byPath = new Map(entries.map((entry) => [entry.path, entry]));
    const targets = selected
      .map((p) => byPath.get(p))
      .filter((entry): entry is DirEntryInfo => Boolean(entry));
    return { pane, tab, entries: targets };
  }

  // ---------- 開啟與外部程式 ----------
  async openEntry(tab: PaneTab, entry: DirEntryInfo) {
    if (this.mode === "phone") {
      if (entry.isDir) {
        await this.navigate(tab, entry.path);
      } else {
        const link = document.createElement("a");
        link.href = api.phoneDownloadUrl(entry.path);
        link.download = entry.name;
        document.body.appendChild(link);
        link.click();
        link.remove();
      }
      return;
    }
    if (entry.isDir) {
      // macOS 套件（.photoslibrary、.app 等）交給系統開啟，不直接瀏覽內部
      if (isPackageEntry(entry)) {
        await this.openDefault(entry.path);
        return;
      }
      await this.navigate(tab, entry.path);
      return;
    }
    const launcher = this.defaultLauncherFor(entry.extension);
    if (launcher) {
      await this.openWith(launcher.id, [entry.path]);
      return;
    }
    await this.openDefault(entry.path);
  }

  defaultLauncherFor(ext: string | null | undefined) {
    const id = this.openWithDefaults[defaultKeyForExtension(ext)];
    if (!id) return null;
    const launcher = this.launchers.find((item) => item.id === id);
    if (!launcher || !launcher.available || launcher.kind === "terminal") return null;
    return launcher;
  }

  private setDefaultLauncherForTargets(launcherId: string, targets: DirEntryInfo[]) {
    const files = targets.filter((item) => !item.isDir);
    if (files.length === 0) return;
    const next = { ...this.openWithDefaults };
    let primaryKey = "";
    for (const file of files) {
      const key = defaultKeyForExtension(file.extension);
      next[key] = launcherId;
      if (!primaryKey) primaryKey = key;
    }
    this.openWithDefaults = next;
    this.saveSoon();
    const launcher = this.launchers.find((item) => item.id === launcherId);
    if (launcher && primaryKey) {
      const extLabel = primaryKey === "__noext__" ? t("list.file") : `.${primaryKey}`;
      this.toast("success", t("toast.defaultSet", { name: launcher.name, ext: extLabel }));
    }
  }

  clearDefaultLauncher(ext: string | null | undefined) {
    const key = defaultKeyForExtension(ext);
    if (!(key in this.openWithDefaults)) return;
    const next = { ...this.openWithDefaults };
    delete next[key];
    this.openWithDefaults = next;
    this.saveSoon();
    this.toast("info", t("toast.defaultCleared"));
  }

  async openDefault(path: string) {
    try {
      await api.openDefault(path);
    } catch (err) {
      this.errorToast(err);
    }
  }

  async openWith(launcherId: string, paths: string[]) {
    if (paths.length === 0) return;
    try {
      await api.openWithLauncher(launcherId, paths);
    } catch (err) {
      this.errorToast(err);
    }
  }

  openInTerminal(dir: string) {
    this.openInTerminalPanel(dir);
  }

  async reveal(path: string) {
    try {
      await api.revealInFileManager(path);
    } catch (err) {
      this.errorToast(err);
    }
  }

  async copyPaths(paths: string[]) {
    try {
      await writeText(paths.join("\n"));
      this.toast("success", t("toast.copiedPath"));
    } catch (err) {
      this.errorToast(err);
    }
  }

  setClipboard(mode: "copy" | "cut", paths: string[]) {
    if (paths.length === 0) return;
    // 不允許複製／剪下整個磁碟根目錄（可能導致對磁碟的危險操作）
    if (paths.some((path) => windowsDriveLetter(path) !== null)) return;
    this.clipboard = { mode, paths: [...paths] };
    this.toast("info", t(mode === "copy" ? "toast.copied" : "toast.cut", { count: paths.length }));
    // 同步寫入系統剪貼簿：Windows 同時提供 CF_HDROP 與虛擬檔案格式，
    // Finder／檔案總管／RustDesk／AnyDesk 都能貼上；失敗要讓使用者知道。
    void api
      .writeFileClipboard(paths, mode === "cut")
      .then((result) => {
        if (result.warning) {
          this.toast("error", t("toast.clipboardVirtualUnavailable"), 6000);
        }
      })
      .catch((err) => this.errorToast(err));
  }

  async paste(paneId: string) {
    const tab = this.getActiveTab(paneId);
    if (!tab) return;
    if (isComputerPath(tab.path)) return;
    if (this.blockIfOffline(tab.path)) return;

    // 優先檢查系統剪貼簿：本機路徑（CF_HDROP/file URL）或
    // 虛擬檔案串流（RustDesk/AnyDesk/RDP 的 FileGroupDescriptorW/FileContents）
    let inspection = null;
    try {
      inspection = await api.inspectFileClipboard(tab.path);
    } catch (err) {
      this.errorToast(err);
      return;
    }

    if (inspection.kind === "virtual") {
      await this.pasteVirtual(tab.path, inspection);
      return;
    }

    let clip: ClipboardState | null = null;
    if (inspection.kind === "paths" && inspection.paths.length > 0) {
      clip = { mode: inspection.cut ? "cut" : "copy", paths: inspection.paths };
      this.clipboard = clip;
    } else if (inspection.hasFileData) {
      // 系統剪貼簿有檔案資料但讀不出可用路徑（例如來源已消失）：
      // 不要退回舊的 App 內部 clipboard 貼錯東西
      this.toast("error", t("toast.clipboardNoFiles"), 6000);
      return;
    }
    if (!clip) clip = this.clipboard;
    if (!clip || clip.paths.length === 0) {
      this.toast("info", t("toast.clipboardNoFiles"));
      return;
    }

    const result = await this.performTransfer(
      clip.mode === "copy" ? "copy" : "move",
      clip.paths,
      tab.path
    );
    if (result && clip.mode === "cut" && result.succeeded.length > 0) {
      // 只清 App 內部狀態；系統剪貼簿保留（與檔案總管行為一致，可再次貼上或自行覆蓋）
      this.clipboard = null;
    }
  }

  private async pasteVirtual(
    destDir: string,
    inspection: ClipboardInspection
  ) {
    if (destDir.startsWith("sftp://")) {
      this.toast("error", t("toast.clipboardVirtualSftpUnsupported"), 6000);
      return;
    }
    let policy: ConflictPolicy = "rename";
    if (inspection.conflicts.length > 0) {
      const roots = [
        ...new Set(
          inspection.entries.map((entry) => entry.relativePath.split(/[\\/]/)[0])
        ),
      ];
      const choice = await this.requestConflict(
        inspection.conflicts,
        roots,
        destDir,
        inspection.cut ? "move" : "copy"
      );
      if (!choice) return;
      policy = choice;
    }

    const opId = newId("op");
    const op: Operation = {
      opId,
      kind: inspection.cut ? "move" : "copy",
      current: 0,
      total: inspection.entries.length,
      currentFile: "",
      bytesDone: 0,
      bytesTotal: inspection.totalBytes,
    };
    this.operations.push(op);
    try {
      const result = await api.pasteVirtualClipboard(
        opId,
        destDir,
        policy,
        inspection.sequence
      );
      const label = t(inspection.cut ? "op.move" : "op.copy");
      const message = result.cancelled
        ? `${label}：${t("op.cancelled")}（${this.makeSummary(result)}）`
        : `${label}：${this.makeSummary(result)}`;
      this.toast(
        result.failed.length > 0 || result.cancelled ? "error" : "success",
        message,
        result.failed.length > 0 ? 8000 : undefined
      );
      if (result.failed.length > 0) {
        this.toast(
          "error",
          result.failed.map((f) => `${f.path}: ${f.message}`).join("\n"),
          8000
        );
      }
      if (!this.undoing && result.destinations.length > 0) {
        this.pushUndo({ kind: "copy", destinations: [...result.destinations] });
      }
      await this.refreshTabsByPaths(new Set([destDir]));
      this.updateDiskSpace();
    } catch (err) {
      this.errorToast(err);
    } finally {
      setTimeout(() => {
        this.operations = this.operations.filter((item) => item.opId !== opId);
      }, 1500);
    }
  }

  private async refreshTabsByPaths(paths: Set<string>) {
    const tasks: Promise<unknown>[] = [];
    for (const pane of this.panes) {
      for (const tab of pane.tabs) {
        if (paths.has(tab.path)) {
          tasks.push(this.loadTab(tab, tab.path, { history: "none", silent: true, keepSelection: true }));
        }
      }
    }
    await Promise.all(tasks);
  }

  private makeSummary(result: OpResult): string {
    return t("op.resultSummary", {
      succeeded: result.succeeded.length,
      skipped: result.skipped.length,
      failed: result.failed.length,
    });
  }

  async performTransfer(
    kind: "copy" | "move",
    sources: string[],
    destDir: string
  ): Promise<OpResult | null> {
    if (sources.length === 0) return null;
    if (this.blockIfOffline(destDir)) return null;
    for (const source of sources) {
      if (this.blockIfOffline(source)) return null;
    }
    let policy: ConflictPolicy = "rename";
    try {
      const conflicts = await api.checkConflicts(sources, destDir);
      if (conflicts.length > 0) {
        const choice = await this.requestConflict(conflicts, sources, destDir, kind);
        if (!choice) return null;
        policy = choice;
      }
    } catch (err) {
      this.errorToast(err);
      return null;
    }

    const opId = newId("op");
    const op: Operation = {
      opId,
      kind,
      current: 0,
      total: sources.length,
      currentFile: "",
      bytesDone: 0,
      bytesTotal: 0,
    };
    this.operations.push(op);

    try {
      const result =
        kind === "copy"
          ? await api.copyFiles(opId, sources, destDir, policy)
          : await api.moveFiles(opId, sources, destDir, policy);
      const label = t(kind === "copy" ? "op.copy" : "op.move");
      const message = result.cancelled
        ? `${label}：${t("op.cancelled")}（${this.makeSummary(result)}）`
        : `${label}：${this.makeSummary(result)}`;
      this.toast(result.failed.length > 0 || result.cancelled ? "error" : "success", message);

      const affected = new Set<string>([destDir]);
      if (kind === "move") {
        for (const source of sources) affected.add(dirname(source));
      }
      if (!this.undoing && result.succeeded.length > 0) {
        if (kind === "copy" && result.destinations.length === result.succeeded.length) {
          this.pushUndo({ kind: "copy", destinations: [...result.destinations] });
        } else if (kind === "move" && result.destinations.length === result.succeeded.length) {
          this.pushUndo({
            kind: "move",
            items: result.succeeded.map((from, index) => ({
              from,
              to: result.destinations[index],
            })),
          });
        }
      }
      await this.refreshTabsByPaths(affected);
      this.updateDiskSpace();
      return result;
    } catch (err) {
      this.errorToast(err);
      return null;
    } finally {
      setTimeout(() => {
        this.operations = this.operations.filter((item) => item.opId !== opId);
      }, 1500);
    }
  }

  async cancelOperation(opId: string) {
    try {
      await api.cancelOperation(opId);
    } catch {
      // ignore
    }
  }

  async deleteEntries(tab: PaneTab, paths: string[], permanent: boolean) {
    if (paths.length === 0) return;
    if (isDriveList(tab)) return;
    if (this.blockIfOffline(tab.path)) return;
    for (const p of paths) {
      if (this.blockIfOffline(p)) return;
    }
    // 網路位置（UNC、SMB、WebDAV、SFTP）沒有回收桶，全部都是網路位置時改採永久刪除（仍會跳出確認並說明原因）
    const forcedByNetwork = !permanent && paths.length > 0 && paths.every((p) => isNetworkPath(p));
    if (forcedByNetwork) {
      permanent = true;
    }
    const messageKey = forcedByNetwork
      ? "dialog.deleteNetworkPermanentMessage"
      : permanent
        ? "dialog.deletePermanentMessage"
        : "dialog.deleteMessage";
    const ok = await this.confirm({
      title: t(permanent ? "dialog.deletePermanentTitle" : "dialog.deleteTitle"),
      message: t(messageKey, {
        count: paths.length,
      }),
      confirmLabel: t(permanent ? "dialog.deletePermanentConfirm" : "dialog.deleteConfirm"),
      danger: true,
    });
    if (!ok) return;

    const opId = newId("op");
    const op: Operation = {
      opId,
      kind: "delete",
      current: 0,
      total: paths.length,
      currentFile: "",
      bytesDone: 0,
      bytesTotal: 0,
    };
    this.operations.push(op);
    let unsupportedPaths: string[] = [];
    try {
      const result = permanent ? await api.deletePermanent(paths) : await api.deleteToTrash(paths);
      const unsupported = !permanent
        ? result.failed.filter((item) => item.code === "NOT_SUPPORTED")
        : [];
      const otherFailed = result.failed.filter((item) => item.code !== "NOT_SUPPORTED");
      unsupportedPaths = unsupported.map((item) => item.path);

      if (otherFailed.length > 0) {
        const reason = otherFailed[0].message ? `（${otherFailed[0].message}）` : "";
        this.toast("error", `${t("op.delete")}：${this.makeSummary(result)}${reason}`);
      } else if (result.succeeded.length > 0 && unsupported.length === 0) {
        this.toast("success", `${t("op.delete")}：${this.makeSummary(result)}`);
      }
      const affected = new Set<string>([tab.path]);
      for (const p of paths) affected.add(dirname(p));
      await this.refreshTabsByPaths(affected);
      this.updateDiskSpace();
    } catch (err) {
      this.errorToast(err);
    } finally {
      setTimeout(() => {
        this.operations = this.operations.filter((item) => item.opId !== opId);
      }, 1000);
    }

    // 混合選取時，對不支援回收桶的網路項目提供「改為永久刪除」的確認流程
    if (unsupportedPaths.length > 0) {
      const maxShown = 5;
      const shown = unsupportedPaths.slice(0, maxShown).map((p) => `• ${basename(p)}`);
      if (unsupportedPaths.length > maxShown) {
        shown.push(`… (+${unsupportedPaths.length - maxShown})`);
      }
      const retryPermanent = await this.confirm({
        title: t("dialog.deleteTrashUnsupportedTitle"),
        message: t("dialog.deleteTrashUnsupportedMessage", {
          count: unsupportedPaths.length,
          names: shown.join("\n"),
        }),
        confirmLabel: t("dialog.deletePermanentConfirm"),
        danger: true,
      });
      if (retryPermanent) {
        try {
          const retryResult = await api.deletePermanent(unsupportedPaths);
          if (retryResult.failed.length > 0) {
            const reason = retryResult.failed[0].message
              ? `（${retryResult.failed[0].message}）`
              : "";
            this.toast("error", `${t("op.delete")}：${this.makeSummary(retryResult)}${reason}`);
          } else {
            this.toast("success", `${t("op.delete")}：${this.makeSummary(retryResult)}`);
          }
          const affected = new Set<string>([tab.path]);
          for (const p of unsupportedPaths) affected.add(dirname(p));
          await this.refreshTabsByPaths(affected);
          this.updateDiskSpace();
        } catch (err) {
          this.errorToast(err);
        }
      }
    }
  }

  /// 預設名稱若與現有項目重複，就在主檔名後加上 (2)、(3)…（與系統檔案總管一致）
  private uniqueDefaultName(tab: PaneTab, name: string, keepExtension: boolean): string {
    const taken = new Set((tab.listing?.entries ?? []).map((entry) => entry.name.toLowerCase()));
    if (!taken.has(name.toLowerCase())) return name;
    const dot = keepExtension ? name.lastIndexOf(".") : -1;
    const base = dot > 0 ? name.slice(0, dot) : name;
    const ext = dot > 0 ? name.slice(dot) : "";
    let n = 2;
    let candidate = `${base} (${n})${ext}`;
    while (taken.has(candidate.toLowerCase())) {
      n += 1;
      candidate = `${base} (${n})${ext}`;
    }
    return candidate;
  }

  async newFolder(paneId: string) {
    const tab = this.getActiveTab(paneId);
    if (!tab) return;
    if (isComputerPath(tab.path)) return;
    if (this.blockIfOffline(tab.path)) return;
    const name = await this.prompt({
      title: t("dialog.newFolderTitle"),
      initial: this.uniqueDefaultName(tab, t("dialog.newFolderDefault"), false),
      placeholder: t("dialog.namePlaceholder"),
      confirmLabel: t("common.ok"),
    });
    if (!name || !name.trim()) return;
    const trimmed = name.trim();
    try {
      const created = await api.mkdir(tab.path, trimmed);
      this.toast("success", t("toast.created", { name: trimmed }));
      if (!this.undoing) this.pushUndo({ kind: "mkdir", path: created });
      await this.reloadTab(tab);
      if (tab.listing?.entries.some((entry) => entry.path === created)) {
        tab.selection = [created];
        tab.focusPath = created;
        tab.anchorPath = created;
      }
    } catch (err) {
      this.errorToast(err);
    }
  }

  async newFile(paneId: string) {
    const tab = this.getActiveTab(paneId);
    if (!tab) return;
    if (isComputerPath(tab.path)) return;
    if (this.blockIfOffline(tab.path)) return;
    const name = await this.prompt({
      title: t("dialog.newFileTitle"),
      initial: this.uniqueDefaultName(tab, t("dialog.newFileDefault"), true),
      placeholder: t("dialog.newFilePlaceholder"),
      confirmLabel: t("common.ok"),
    });
    if (!name || !name.trim()) return;
    const trimmed = name.trim();
    try {
      const created = await api.createFile(tab.path, trimmed);
      this.toast("success", t("toast.created", { name: trimmed }));
      if (!this.undoing) this.pushUndo({ kind: "create", path: created });
      await this.reloadTab(tab);
      if (tab.listing?.entries.some((entry) => entry.path === created)) {
        tab.selection = [created];
        tab.focusPath = created;
        tab.anchorPath = created;
      }
    } catch (err) {
      this.errorToast(err);
    }
  }

  renameEntry(tab: PaneTab, entry: DirEntryInfo) {
    this.startRename(tab, entry);
  }

  startRename(tab: PaneTab, entry: DirEntryInfo) {
    if (isDriveList(tab) || windowsDriveLetter(entry.path) !== null) return;
    if (!tab.selection.includes(entry.path)) {
      tab.selection = [entry.path];
      tab.focusPath = entry.path;
      tab.anchorPath = entry.path;
    }
    this.renaming = { tabId: tab.id, path: entry.path };
  }

  cancelRename() {
    this.renaming = null;
  }

  async commitRename(tab: PaneTab, entry: DirEntryInfo, newName: string): Promise<boolean> {
    const trimmed = newName.trim();
    if (!trimmed || trimmed === entry.name) {
      this.renaming = null;
      return true;
    }
    if (isDriveList(tab) || windowsDriveLetter(entry.path) !== null) {
      this.renaming = null;
      return false;
    }
    if (this.blockIfOffline(tab.path) || this.blockIfOffline(entry.path)) return false;
    try {
      const renamed = await api.rename(entry.path, trimmed);
      this.toast("success", t("toast.renamed", { name: trimmed }));
      this.renaming = null;
      if (!this.undoing) this.pushUndo({ kind: "rename", from: entry.path, to: renamed });
      await this.reloadTab(tab);
      if (tab.listing?.entries.some((item) => item.path === renamed)) {
        tab.selection = [renamed];
        tab.focusPath = renamed;
        tab.anchorPath = renamed;
      }
      return true;
    } catch (err) {
      this.errorToast(err);
      return false;
    }
  }

  // ---------- 檢視、版面與復原 ----------
  setViewMode(mode: ViewMode) {
    if (this.viewMode === mode) return;
    this.viewMode = mode;
    this.saveSoon();
  }

  hasColumn(key: ColumnKey): boolean {
    return this.visibleColumns.includes(key);
  }

  neededFields(): ListFields {
    return {
      size: this.visibleColumns.includes("size"),
      modified: this.visibleColumns.includes("modified"),
    };
  }

  private async reloadAllListings() {
    const tasks: Promise<unknown>[] = [];
    for (const pane of this.panes) {
      for (const tab of pane.tabs) {
        if (tab.listing) {
          tasks.push(
            this.loadTab(tab, tab.path, { history: "none", silent: true, keepSelection: true })
          );
        }
      }
    }
    await Promise.all(tasks);
  }

  setColumnVisible(key: ColumnKey, visible: boolean) {
    if (key === "name") return;
    if (this.visibleColumns.includes(key) === visible) return;
    const wanted = new Set<ColumnKey>(this.visibleColumns);
    if (visible) wanted.add(key);
    else wanted.delete(key);
    wanted.add("name");
    const next = ALL_COLUMNS.filter((col) => wanted.has(col));
    this.visibleColumns = next;
    for (const pane of this.panes) {
      for (const tab of pane.tabs) {
        if (!next.includes(tab.sortKey as ColumnKey)) {
          tab.sortKey = "name";
          tab.sortDir = "asc";
        }
      }
    }
    this.saveSoon();
    void this.reloadAllListings();
  }

  setColumnWidth(key: ColumnKey, width: number, persist = true) {
    const clamped = Math.max(
      COLUMN_MIN_WIDTH[key],
      Math.min(COLUMN_MAX_WIDTH, Math.round(width))
    );
    if (this.columnWidths[key] === clamped) return;
    this.columnWidths = { ...this.columnWidths, [key]: clamped };
    if (persist) this.saveSoon();
  }

  resetColumnWidth(key: ColumnKey) {
    this.setColumnWidth(key, DEFAULT_COLUMN_WIDTHS[key]);
  }

  resetAllColumnWidths() {
    this.columnWidths = { ...DEFAULT_COLUMN_WIDTHS };
    this.saveSoon();
  }

  setAutoPreview(enabled: boolean) {
    if (this.autoPreview === enabled) return;
    this.autoPreview = enabled;
    this.saveSoon();
  }

  getSizing(layout: LayoutPreset): LayoutSizing {
    return this.layoutSizing[layout] ?? defaultLayoutSizing(layout);
  }

  setSizing(layout: LayoutPreset, sizing: LayoutSizing) {
    this.layoutSizing = { ...this.layoutSizing, [layout]: sizing };
    this.saveSoon();
  }

  resetSizing(layout: LayoutPreset) {
    this.setSizing(layout, defaultLayoutSizing(layout));
  }

  private pushUndo(action: UndoAction) {
    this.undoStack.push(action);
    if (this.undoStack.length > 30) this.undoStack.shift();
  }

  async undo() {
    const action = this.undoStack.pop();
    if (!action) {
      this.toast("info", t("toast.nothingToUndo"));
      return;
    }
    this.undoing = true;
    const affected = new Set<string>();
    let ok = true;
    try {
      if (action.kind === "rename") {
        try {
          await api.rename(action.to, basename(action.from));
          affected.add(dirname(action.to));
          affected.add(dirname(action.from));
        } catch (err) {
          this.errorToast(err);
          ok = false;
        }
      } else if (action.kind === "mkdir") {
        try {
          const listing = await api.listDir(action.path);
          if (listing.entries.length > 0) {
            this.toast("error", t("toast.undoFolderNotEmpty"));
            ok = false;
          } else {
            const result = await api.deleteToTrash([action.path]);
            if (result.failed.length > 0) {
              this.toast("error", t("toast.undoFailed"));
              ok = false;
            }
            affected.add(dirname(action.path));
          }
        } catch (err) {
          this.errorToast(err);
          ok = false;
        }
      } else if (action.kind === "create") {
        try {
          // 只有仍是空白檔案才允許復原，避免刪掉使用者已寫入內容的檔案
          const info = await api.getFileInfo(action.path);
          if (info.size > 0) {
            this.toast("error", t("toast.undoFileNotEmpty"));
            ok = false;
          } else {
            const result = await api.deleteToTrash([action.path]);
            if (result.failed.length > 0) {
              this.toast("error", t("toast.undoFailed"));
              ok = false;
            }
            affected.add(dirname(action.path));
          }
        } catch (err) {
          this.errorToast(err);
          ok = false;
        }
      } else if (action.kind === "copy") {
        try {
          const result = await api.deleteToTrash(action.destinations);
          if (result.failed.length > 0) {
            this.toast("error", t("toast.undoFailed"));
            ok = false;
          }
          for (const dest of action.destinations) affected.add(dirname(dest));
        } catch (err) {
          this.errorToast(err);
          ok = false;
        }
      } else if (action.kind === "move") {
        for (const item of action.items) {
          try {
            const result = await api.moveFiles(newId("op"), [item.to], dirname(item.from), "rename");
            if (result.failed.length > 0 || result.succeeded.length === 0) {
              ok = false;
            }
            affected.add(dirname(item.to));
            affected.add(dirname(item.from));
          } catch (err) {
            this.errorToast(err);
            ok = false;
          }
        }
      }
      if (ok) this.toast("success", t("toast.undoDone"));
      if (affected.size > 0) {
        await this.refreshTabsByPaths(affected);
        this.updateDiskSpace();
      }
    } finally {
      this.undoing = false;
    }
  }

  // ---------- 拖放與分頁排序 ----------
  startPathDrag(paths: string[], sourcePaneId: string) {
    const unique = [...new Set(paths)];
    if (unique.length === 0) return;
    this.dragPaths = unique;
    this.dragSourcePaneId = sourcePaneId;
    this.dragActive = true;
    this.dragHoverDir = null;
    this.dragHoverTerminalId = null;
    this.dragDefaultKind = null;
  }

  /** 後端判斷預設動作；失敗時保守採用複製（不會刪除來源） */
  async resolveDefaultTransferKind(paths: string[], destDir: string): Promise<"copy" | "move"> {
    try {
      return await api.defaultTransferKind(paths, destDir);
    } catch {
      return "copy";
    }
  }

  private dragDefaultSeq = 0;

  private isHoveringSameFolder(dir: string | null): boolean {
    if (!dir || !this.dragSourcePaneId) return false;
    const sourceTab = this.getActiveTab(this.dragSourcePaneId);
    return Boolean(sourceTab && sourceTab.path === dir);
  }

  /** 游標懸停目標改變時，更新游標提示所用的預設動作 */
  setDragHover(dir: string | null) {
    if (dir === this.dragHoverDir) return;
    this.dragHoverDir = dir;
    this.dragDefaultKind = null;
    const seq = ++this.dragDefaultSeq;
    if (!dir || this.dragPaths.length === 0 || this.isHoveringSameFolder(dir)) return;
    void this.resolveDefaultTransferKind(this.dragPaths, dir).then((kind) => {
      if (seq !== this.dragDefaultSeq) return;
      this.dragDefaultKind = kind;
      if (this.dragGhost && this.dragGhost.mode === "none") {
        this.updateDragGhost(this.dragGhost.x, this.dragGhost.y, kind);
      }
    });
  }

  /**
   * 依懸停目標與修飾鍵決定游標提示動作：
   * - 無有效目標：none
   * - 同資料夾：僅 Ctrl／Alt 為 copy，其餘 none（放開不會動作）
   * - 異資料夾：Ctrl／Alt → copy；Shift → move；其餘依後端預設（解析完成前為 none，避免誤閃）
   */
  /** 內部拖曳懸停終端機：放開時插入路徑，不做檔案傳輸 */
  setDragHoverTerminal(paneId: string | null) {
    if (paneId === this.dragHoverTerminalId) return;
    this.dragHoverTerminalId = paneId;
    if (paneId) {
      this.dragHoverDir = null;
      this.dragDefaultKind = null;
      this.dragDefaultSeq++;
    }
  }

  dragModeFor(ev: {
    ctrlKey: boolean;
    altKey: boolean;
    shiftKey: boolean;
  }): "copy" | "move" | "none" {
    if (this.dragHoverTerminalId) return "copy";
    if (!this.dragHoverDir) return "none";
    if (this.isHoveringSameFolder(this.dragHoverDir)) {
      return ev.ctrlKey || ev.altKey ? "copy" : "none";
    }
    if (ev.ctrlKey || ev.altKey) return "copy";
    if (ev.shiftKey) return "move";
    return this.dragDefaultKind ?? "none";
  }

  updateDragGhost(clientX: number, clientY: number, mode: "copy" | "move" | "none") {
    const count = this.dragPaths.length;
    if (count === 0) {
      this.dragGhost = null;
      return;
    }
    const target = count === 1 ? basename(this.dragPaths[0]) : t("drag.items", { count });
    let prefix: string | null = null;
    if (this.dragHoverTerminalId) prefix = t("drag.insertTerminal");
    else if (mode === "copy") prefix = t("drag.copy");
    else if (mode === "move") prefix = t("drag.move");
    else if (this.isHoveringSameFolder(this.dragHoverDir)) prefix = t("drag.sameFolder");
    else if (!this.dragHoverDir) prefix = t("drag.cannotDrop");
    const label = prefix ? `${prefix}：${target}` : target;
    this.dragGhost = { x: clientX, y: clientY, label, mode };
  }

  endPathDrag() {
    this.dragPaths = [];
    this.dragSourcePaneId = null;
    this.dragActive = false;
    this.dragHoverDir = null;
    this.dragHoverTerminalId = null;
    this.dragDefaultKind = null;
    this.dragDefaultSeq++;
    this.dragGhost = null;
  }

  startTabDrag(paneId: string, tabId: string) {
    this.dragTab = { paneId, tabId };
  }

  endTabDrag() {
    this.dragTab = null;
  }

  reorderTab(paneId: string, fromTabId: string, toTabId: string) {
    if (fromTabId === toTabId) return;
    const pane = this.getPane(paneId);
    if (!pane) return;
    const from = pane.tabs.findIndex((item) => item.id === fromTabId);
    const to = pane.tabs.findIndex((item) => item.id === toTabId);
    if (from === -1 || to === -1) return;
    const [moved] = pane.tabs.splice(from, 1);
    pane.tabs.splice(to, 0, moved);
    this.saveSoon();
  }

  /**
   * 放開拖曳。`forced` 為修飾鍵強制的動作（true＝複製、false＝移動、null＝依預設）。
   */
  async dropPathsInto(targetDir: string, sourcePaneId: string | null, forced: boolean | null) {
    const paths = [...this.dragPaths];
    this.endPathDrag();
    if (paths.length === 0) return;
    if (sourcePaneId) {
      const sourceTab = this.getActiveTab(sourcePaneId);
      if (sourceTab && sourceTab.path === targetDir) {
        // 同目錄拖放：只有明確要求複製時才產生副本，否則不動作
        if (forced !== true) return;
      }
    }
    let copy = forced;
    if (copy === null) {
      copy = (await this.resolveDefaultTransferKind(paths, targetDir)) === "copy";
    }
    await this.performTransfer(copy ? "copy" : "move", paths, targetDir);
  }

  /** 要求 ShellPanel 把路徑插入指定終端機 pane 的輸入（不自動執行） */
  requestShellDrop(paneId: string, paths: string[]) {
    const unique = [...new Set(paths)];
    if (!paneId || unique.length === 0) return;
    this.shellDropRequest = { paneId, paths: unique, seq: ++this.shellDropSeq };
  }

  /** 內部拖曳放開在終端機上：結束拖曳並送出插入請求 */
  dropPathsOnTerminal(paneId: string) {
    const paths = [...this.dragPaths];
    this.endPathDrag();
    this.requestShellDrop(paneId, paths);
  }

  async importDropped(paths: string[], destDir: string) {
    if (paths.length === 0) return;
    await this.performTransfer("copy", paths, destDir);
  }

  // ---------- 分頁與版面 ----------
  async newTab(paneId: string, path?: string, activate = true) {
    const pane = this.getPane(paneId);
    if (!pane) return;
    const basePath = path ?? this.getActiveTab(paneId)?.path ?? this.systemDirs?.home ?? "/";
    const created = this.createTab(basePath);
    pane.tabs.push(created);
    // 從 reactive 陣列取回代理物件，後續 loadTab 的變更才會觸發 UI 更新
    const tab = pane.tabs[pane.tabs.length - 1] ?? created;
    if (activate) {
      pane.activeTabId = tab.id;
      this.activatePane(paneId);
    }
    await this.loadTab(tab, basePath, { history: "initial" });
    this.syncWatchers();
    this.saveSoon();
  }

  closeTab(paneId: string, tabId: string) {
    const pane = this.getPane(paneId);
    if (!pane || pane.tabs.length <= 1) return;
    const index = pane.tabs.findIndex((tab) => tab.id === tabId);
    if (index === -1) return;
    const closing = pane.tabs[index];
    if (closing.search?.running) {
      void api.cancelSearch(closing.search.id).catch(() => {});
    }
    pane.tabs.splice(index, 1);
    if (pane.activeTabId === tabId) {
      pane.activeTabId = pane.tabs[Math.min(index, pane.tabs.length - 1)].id;
    }
    this.syncWatchers();
    this.saveSoon();
  }

  async setActiveTab(paneId: string, tabId: string) {
    const pane = this.getPane(paneId);
    if (!pane) return;
    pane.activeTabId = tabId;
    this.activatePane(paneId);
    await this.ensurePaneLoaded(pane);
    this.syncWatchers();
    this.updateDiskSpace();
    this.saveSoon();
  }

  cycleTab(paneId: string, delta: number) {
    const pane = this.getPane(paneId);
    if (!pane || pane.tabs.length < 2) return;
    const index = pane.tabs.findIndex((tab) => tab.id === pane.activeTabId);
    const next = (index + delta + pane.tabs.length) % pane.tabs.length;
    void this.setActiveTab(paneId, pane.tabs[next].id);
  }

  async setLayout(layout: LayoutPreset) {
    if (this.layout === layout) return;
    this.layout = layout;
    await Promise.all(this.visiblePanes().map((pane) => this.ensurePaneLoaded(pane)));
    this.syncWatchers();
    this.saveSoon();
  }

  // ---------- 工作狀態快照 ----------
  /// 擷取目前版面與各窗格分頁，作為快照內容（深拷貝，之後的變更不影響快照）
  private captureSnapshotState(): Omit<
    WorkspaceSnapshot,
    "id" | "name" | "createdAt" | "updatedAt"
  > {
    return {
      layout: this.layout,
      activePane: Math.max(
        0,
        this.visiblePanes().findIndex((pane) => pane.id === this.activePaneId)
      ),
      viewMode: this.viewMode,
      showHidden: this.showHidden,
      sidebarOpen: this.sidebarOpen,
      sidebarWidth: this.sidebarWidth,
      layoutSizing: cloneLayoutSizing(this.layoutSizing),
      panes: normalizeSnapshotPanes(
        this.panes.map((pane) => ({
          activeIndex: Math.max(
            0,
            pane.tabs.findIndex((tab) => tab.id === pane.activeTabId)
          ),
          tabs: pane.tabs.map((tab) => ({
            path: tab.pendingPath ?? tab.path,
            sortKey: tab.sortKey,
            sortDir: tab.sortDir,
            history: [...tab.history],
            historyIndex: tab.historyIndex,
            filter: tab.filter,
            searchQuery: tab.search?.query ?? tab.pendingSearchQuery ?? null,
          })),
        }))
      ),
    };
  }

  findSnapshotByName(name: string): WorkspaceSnapshot | undefined {
    const clean = name.trim().toLowerCase();
    if (!clean) return undefined;
    return this.snapshots.find(
      (snapshot) => snapshot.name.trim().toLowerCase() === clean
    );
  }

  /// 建立新快照；名稱空白或與既有快照重複時回傳 null（覆蓋請用 overwriteSnapshot）
  createSnapshot(name: string): WorkspaceSnapshot | null {
    const clean = name.trim().slice(0, MAX_SNAPSHOT_NAME_LENGTH);
    if (!clean || this.findSnapshotByName(clean)) return null;
    if (this.snapshots.length >= MAX_SNAPSHOTS) {
      this.toast("error", t("toast.snapshotLimit", { count: MAX_SNAPSHOTS }));
      return null;
    }
    const now = Date.now();
    const snapshot: WorkspaceSnapshot = {
      id: newId("snapshot"),
      name: clean,
      createdAt: now,
      updatedAt: now,
      ...this.captureSnapshotState(),
    };
    this.snapshots = [snapshot, ...this.snapshots];
    this.saveSoon();
    this.toast("success", t("toast.snapshotCreated", { name: clean }));
    return snapshot;
  }

  /// 以目前狀態覆蓋既有快照（保留 id 與建立時間，更新時間與名稱）
  overwriteSnapshot(id: string, name?: string): boolean {
    const index = this.snapshots.findIndex((snapshot) => snapshot.id === id);
    if (index === -1) return false;
    const existing = this.snapshots[index];
    const clean = (name ?? existing.name).trim().slice(0, MAX_SNAPSHOT_NAME_LENGTH);
    if (!clean) return false;
    const updated: WorkspaceSnapshot = {
      ...existing,
      name: clean,
      updatedAt: Date.now(),
      ...this.captureSnapshotState(),
    };
    this.snapshots = [
      updated,
      ...this.snapshots.filter((snapshot) => snapshot.id !== id),
    ];
    this.saveSoon();
    this.toast("success", t("toast.snapshotUpdated", { name: clean }));
    return true;
  }

  renameSnapshot(id: string, name: string): boolean {
    const clean = name.trim().slice(0, MAX_SNAPSHOT_NAME_LENGTH);
    if (!clean) return false;
    const duplicate = this.findSnapshotByName(clean);
    if (duplicate && duplicate.id !== id) {
      this.toast("error", t("toast.snapshotNameTaken", { name: clean }));
      return false;
    }
    const snapshot = this.snapshots.find((item) => item.id === id);
    if (!snapshot) return false;
    snapshot.name = clean;
    this.snapshots = [...this.snapshots];
    this.saveSoon();
    return true;
  }

  deleteSnapshot(id: string) {
    const snapshot = this.snapshots.find((item) => item.id === id);
    if (!snapshot) return;
    this.snapshots = this.snapshots.filter((item) => item.id !== id);
    this.saveSoon();
    this.toast("success", t("toast.snapshotDeleted", { name: snapshot.name }));
  }

  /// 還原快照：整組套用版面與分頁，取代目前狀態（快照本身不變）
  async restoreSnapshot(id: string): Promise<boolean> {
    const snapshot = this.snapshots.find((item) => item.id === id);
    if (!snapshot) return false;
    for (const pane of this.panes) {
      for (const tab of pane.tabs) {
        if (tab.search?.running) {
          void api.cancelSearch(tab.search.id).catch(() => {});
        }
      }
    }
    this.layout = snapshot.layout;
    this.viewMode = snapshot.viewMode;
    this.showHidden = snapshot.showHidden;
    this.sidebarOpen = snapshot.sidebarOpen;
    this.sidebarWidth = snapshot.sidebarWidth;
    this.layoutSizing = cloneLayoutSizing(snapshot.layoutSizing);
    this.panes = this.buildPanes(
      snapshot.panes,
      [],
      this.systemDirs?.home ?? "/"
    );
    const visibleCount = layoutCount(this.layout);
    this.activePaneId = `pane-${Math.max(0, Math.min(visibleCount - 1, snapshot.activePane)) + 1}`;
    this.dialog = null;
    this.contextMenu = null;
    this.renaming = null;
    if (this.editingAddress) this.setEditingAddress(false);
    await Promise.all(this.visiblePanes().map((pane) => this.ensurePaneLoaded(pane)));
    this.syncWatchers();
    this.updateDiskSpace();
    this.saveSoon();
    this.toast("success", t("toast.snapshotRestored", { name: snapshot.name }));
    return true;
  }

  private systemThemeQuery: MediaQueryList | null = null;
  private systemThemeHandler: (() => void) | null = null;

  applyTheme() {
    if (typeof document === "undefined") return;
    const resolved =
      this.theme === "system"
        ? window.matchMedia("(prefers-color-scheme: dark)").matches
          ? "dark"
          : "light"
        : this.theme;
    const root = document.documentElement;
    root.dataset.theme = resolved;
    root.style.colorScheme =
      resolved === "light" ||
      resolved === "nord" ||
      resolved === "sepia" ||
      resolved === "sakura" ||
      resolved === "lavender"
        ? "light"
        : "dark";
    try {
      localStorage.setItem("filemgra-theme", this.theme);
    } catch {
      // ignore storage errors
    }
  }

  private watchSystemTheme() {
    if (typeof window === "undefined" || this.systemThemeQuery) return;
    this.systemThemeQuery = window.matchMedia("(prefers-color-scheme: dark)");
    this.systemThemeHandler = () => {
      if (this.theme === "system") this.applyTheme();
    };
    this.systemThemeQuery.addEventListener("change", this.systemThemeHandler);
  }

  setTheme(theme: ThemeId) {
    this.theme = theme;
    this.applyTheme();
    this.saveSoon();
  }

  applyVisualEffects() {
    if (typeof document === "undefined") return;
    document.documentElement.dataset.effects = this.visualEffects ? "on" : "off";
  }

  setVisualEffects(enabled: boolean) {
    this.visualEffects = enabled;
    this.applyVisualEffects();
    this.saveSoon();
  }

  toggleShowHidden() {
    this.showHidden = !this.showHidden;
    this.saveSoon();
  }

  setShellPanelOpen(open: boolean) {
    this.shellPanelOpen = open;
    this.saveSoon();
  }

  toggleShellPanel() {
    this.setShellPanelOpen(!this.shellPanelOpen);
  }

  setShellPanelHeight(height: number, persist = true) {
    this.shellPanelHeight = Math.max(120, Math.min(900, Math.round(height)));
    if (persist) this.saveSoon();
  }

  setShellDefaultProfile(profileId: string | null) {
    this.shellDefaultProfile = profileId;
    this.saveSoon();
  }

  setShellCopyOnSelect(enabled: boolean) {
    this.shellCopyOnSelect = enabled;
    this.shellCopyOnSelectDefaultOffV1 = true;
    this.saveSoon();
  }

  setShellFontSize(size: number) {
    this.shellFontSize = Math.max(8, Math.min(32, Math.round(size)));
    this.saveSoon();
  }

  /** 在下方終端機面板新增分頁開啟指定資料夾（預設 profile） */
  openInTerminalPanel(dir: string) {
    if (dir.startsWith("sftp://")) {
      this.toast("error", t("shell.sftpUnsupported"));
      return;
    }
    this.setShellPanelOpen(true);
    this.shellOpenRequest = { dir, seq: ++this.shellOpenSeq };
  }

  toggleSidebar() {
    this.sidebarOpen = !this.sidebarOpen;
    this.saveSoon();
  }

  setSidebarWidth(width: number) {
    this.sidebarWidth = Math.max(160, Math.min(520, Math.round(width)));
    this.saveSoon();
  }

  resetSidebarWidth() {
    this.sidebarWidth = 228;
    this.saveSoon();
  }

  setPreviewPanelSize(size: { width: number; height: number | null }) {
    this.previewPanelSize = {
      width: Math.max(260, Math.round(size.width)),
      height: size.height === null ? null : Math.max(200, Math.round(size.height)),
    };
    this.saveSoon();
  }

  resetPreviewPanelSize() {
    this.previewPanelSize = { width: 380, height: null };
    this.saveSoon();
  }

  toggleSidebarSection(key: string) {
    this.sidebarCollapsed = {
      ...this.sidebarCollapsed,
      [key]: !this.sidebarCollapsed[key],
    };
    this.saveSoon();
  }

  // ---------- 搜尋 ----------
  async startSearch(tab: PaneTab, query: string) {
    if (this.mode === "phone") return;
    const q = query.trim();
    if (tab.search?.running) {
      await api.cancelSearch(tab.search.id).catch(() => {});
    }
    if (!q) {
      tab.search = null;
      this.normalizeSortOutsideSearch(tab);
      return;
    }
    const searchId = newId("search");
    tab.filter = q;
    tab.selection = [];
    tab.focusPath = null;
    tab.anchorPath = null;
    tab.search = {
      id: searchId,
      root: tab.path,
      query: q,
      results: [],
      running: true,
      total: 0,
      cancelled: false,
      done: false,
      error: null,
    };
    try {
      await api.searchFiles(searchId, tab.path, q, {
        includeHidden: this.showHidden,
        caseSensitive: false,
        maxResults: 3000,
      });
    } catch (err) {
      tab.search = null;
      this.normalizeSortOutsideSearch(tab);
      this.errorToast(err);
    }
  }

  async stopSearch(tab: PaneTab) {
    if (tab.search?.running) {
      await api.cancelSearch(tab.search.id).catch(() => {});
    }
  }

  async clearSearch(tab: PaneTab) {
    if (tab.search?.running) {
      void api.cancelSearch(tab.search.id).catch(() => {});
    }
    tab.search = null;
    this.normalizeSortOutsideSearch(tab);
    tab.filter = "";
  }

  // ---------- 啟動器與網路位置 ----------
  async refreshLaunchers() {
    this.launchers = await api.listLaunchers().catch(() => []);
  }

  async saveLauncher(input: LauncherInput) {
    try {
      await api.saveLauncher(input);
      await this.refreshLaunchers();
      this.toast("success", t("toast.launcherSaved"));
      return true;
    } catch (err) {
      this.errorToast(err);
      return false;
    }
  }

  async deleteLauncher(id: string) {
    try {
      await api.deleteLauncher(id);
      await this.refreshLaunchers();
      this.toast("success", t("toast.launcherDeleted"));
      return true;
    } catch (err) {
      this.errorToast(err);
      return false;
    }
  }

  async refreshNetworkLocations() {
    this.networkLocations = await api.listNetworkLocations().catch(() => []);
  }

  async saveNetworkLocation(input: NetworkLocationInput) {
    try {
      const previous = input.id
        ? this.networkLocations.find((item) => item.id === input.id)
        : undefined;
      await api.saveNetworkLocation(input);
      if (input.kind === "sftp") {
        const key = sftpCacheKey({
          id: input.id ?? "",
          name: input.name,
          kind: "sftp",
          address: input.address,
          username: input.username ?? null,
        });
        if (key.includes("@")) {
          if (input.authMethod === "key") {
            // 改用 SSH 金鑰：清除系統憑證中的密碼，並以空字串標記工作階段已處理登入
            this.sessionPasswords[key] = "";
            await api.sftpDeletePassword(key).catch(() => {});
          } else if (!input.rememberPassword) {
            // 取消記住密碼：只清除系統憑證，保留本次工作階段記憶體中的密碼避免重新詢問
            await api.sftpDeletePassword(key).catch(() => {});
          }
        }
        // 位址或帳號改變後，清除舊 authority 遺留在系統憑證管理員中的密碼
        if (previous && previous.kind === "sftp") {
          const oldKey = sftpCacheKey(previous);
          if (oldKey.includes("@") && oldKey !== key) {
            delete this.sessionPasswords[oldKey];
            await api.sftpDeletePassword(oldKey).catch(() => {});
          }
        }
      }
      await this.refreshNetworkLocations();
      return true;
    } catch (err) {
      this.errorToast(err);
      return false;
    }
  }

  async deleteNetworkLocation(id: string) {
    const mounted = this.mountedNetworks[id];
    if (mounted) {
      const loc = this.networkLocations.find((item) => item.id === id);
      if (loc) {
        await api.unmountNetworkLocation(loc, mounted).catch(() => {});
      }
      const next = { ...this.mountedNetworks };
      delete next[id];
      this.mountedNetworks = next;
    }
    if (id in this.networkStatus) {
      const nextStatus = { ...this.networkStatus };
      delete nextStatus[id];
      this.networkStatus = nextStatus;
    }
    try {
      await api.deleteNetworkLocation(id);
      await this.refreshNetworkLocations();
      return true;
    } catch (err) {
      this.errorToast(err);
      return false;
    }
  }

  private clearNetworkStatus(id: string) {
    if (!(id in this.networkStatus)) return;
    const nextStatus = { ...this.networkStatus };
    delete nextStatus[id];
    this.networkStatus = nextStatus;
  }

  /// 合併本次工作階段暫存的 SFTP 使用者名稱與驗證設定
  private effectiveSftpLocation(location: NetworkLocation): NetworkLocation {
    if (location.kind !== "sftp") return location;
    let next = location;
    if (!sftpLoginUsername(next)) {
      const cachedUser = this.sessionSftpUsernames[next.id];
      if (cachedUser) next = withSftpUsername(next, cachedUser);
    }
    const override = this.sessionSftpSettings[next.id];
    if (override && !next.authMethod && !next.keyPath) {
      next = {
        ...next,
        authMethod: override.authMethod,
        keyPath: override.keyPath || null,
        rememberPassword: override.rememberPassword,
      };
    }
    return next;
  }

  private askSftpLogin(location: NetworkLocation, titleKey: string) {
    return new Promise<SftpLoginResult | null>((resolve) => {
      this.settlePendingDialogs();
      this.sftpLoginResolver = resolve;
      this.dialog = {
        type: "sftpLogin",
        title: t(titleKey),
        username: sftpLoginUsername(location),
        authMethod: sftpAuthMethodOf(location),
        keyPath: location.keyPath ?? "",
        rememberPassword: location.rememberPassword === true,
        confirmLabel: t("dialog.networkConnect"),
      };
    });
  }

  /// 套用 SFTP 登入視窗的設定；已儲存的網路位置會同步寫回設定檔
  private async applySftpLogin(
    baseLocation: NetworkLocation,
    current: NetworkLocation,
    previousKey: string | null,
    entered: SftpLoginResult
  ): Promise<{ location: NetworkLocation; cacheKey: string; password: string | null }> {
    let next: NetworkLocation = {
      ...withSftpUsername(current, entered.username),
      username: entered.username,
      authMethod: entered.authMethod,
      keyPath: entered.authMethod === "key" ? entered.keyPath || null : null,
      rememberPassword: entered.authMethod === "password" ? entered.rememberPassword : false,
    };
    const cacheKey = sftpCacheKey(next);
    if (previousKey && previousKey !== cacheKey) {
      // 只清除本次工作階段的快取；舊 authority 的系統憑證保留，
      // 避免使用者只是修正打錯的帳號或切換帳號時就永久刪除原本的密碼。
      delete this.sessionPasswords[previousKey];
    }
    this.sessionSftpUsernames[baseLocation.id] = entered.username;
    const isSavedLocation = !baseLocation.id.startsWith("sftp-direct:");
    if (isSavedLocation) {
      try {
        await api.saveNetworkLocation({
          id: baseLocation.id,
          name: baseLocation.name,
          kind: "sftp",
          address: next.address,
          username: entered.username,
          authMethod: entered.authMethod,
          keyPath: next.keyPath,
          rememberPassword: next.rememberPassword,
        });
        await this.refreshNetworkLocations();
      } catch (err) {
        this.errorToast(err);
      }
    } else {
      this.sessionSftpSettings[baseLocation.id] = {
        authMethod: entered.authMethod,
        keyPath: entered.keyPath,
        rememberPassword: entered.rememberPassword,
      };
    }
    let password: string | null = null;
    if (entered.authMethod === "password") {
      password = entered.password;
      this.sessionPasswords[cacheKey] = entered.password;
    } else {
      // 使用 SSH 金鑰：以空字串標記此 authority 已處理過登入
      this.sessionPasswords[cacheKey] = "";
    }
    return { location: next, cacheKey, password };
  }

  /// 連線成功後才寫入或清除系統憑證管理員，避免錯誤密碼覆蓋已儲存的憑證
  private async persistSftpCredential(
    location: NetworkLocation,
    cacheKey: string,
    password: string | null
  ) {
    if (location.kind !== "sftp" || !cacheKey.includes("@")) return;
    const method = sftpAuthMethodOf(location);
    if (method === "password" && location.rememberPassword === true && password) {
      try {
        await api.sftpSavePassword(cacheKey, password);
      } catch (err) {
        this.errorToast(err);
      }
    } else if (method === "key" || location.rememberPassword !== true) {
      await api.sftpDeletePassword(cacheKey).catch(() => {});
    }
  }

  async mountNetwork(location: NetworkLocation, navigate = true, password?: string) {
    let effectiveLocation = this.effectiveSftpLocation(location);
    let cacheKey = location.kind === "sftp" ? sftpCacheKey(effectiveLocation) : null;
    this.networkStatus = { ...this.networkStatus, [location.id]: "connecting" };
    try {
      let pw: string | null = null;
      // 本次密碼是否來自系統憑證管理員；僅在此情況下驗證失敗並取消才刪除已儲存憑證
      let usingStoredPassword = false;
      if (cacheKey) {
        const method = sftpAuthMethodOf(effectiveLocation);
        if (password !== undefined && method === "password") {
          pw = password;
          if (cacheKey.includes("@")) this.sessionPasswords[cacheKey] = password;
        } else if (method === "key") {
          // 使用 SSH 金鑰：直接連線，不再詢問密碼
          if (cacheKey.includes("@")) this.sessionPasswords[cacheKey] = "";
          pw = null;
        } else {
          if (cacheKey.includes("@") && this.sessionPasswords[cacheKey]) {
            pw = this.sessionPasswords[cacheKey];
          } else if (cacheKey.includes("@")) {
            // 已勾選記住密碼，或直接輸入網址，先嘗試系統憑證管理員中的密碼
            const canUseSaved =
              effectiveLocation.rememberPassword === true ||
              location.id.startsWith("sftp-direct:");
            if (canUseSaved) {
              const saved = await api.sftpLoadPassword(cacheKey).catch(() => null);
              if (saved) {
                pw = saved;
                usingStoredPassword = true;
                this.sessionPasswords[cacheKey] = saved;
              }
            }
          }
          if (pw === null) {
            const entered = await this.askSftpLogin(effectiveLocation, "dialog.sftpLoginTitle");
            if (entered === null) {
              this.clearNetworkStatus(location.id);
              return null;
            }
            const applied = await this.applySftpLogin(
              location,
              effectiveLocation,
              cacheKey,
              entered
            );
            effectiveLocation = applied.location;
            cacheKey = applied.cacheKey;
            pw = applied.password;
            usingStoredPassword = false;
          }
        }
      } else {
        pw = password ?? null;
      }
      let mountPath: string | null = null;
      for (let attempt = 0; attempt < 3; attempt++) {
        try {
          mountPath = await withTimeout(
            api.mountNetworkLocation(effectiveLocation, pw ? pw : null),
            NETWORK_LOAD_TIMEOUT_MS,
            () => ({
              code: "NETWORK_OFFLINE",
              message: `network location timed out: ${effectiveLocation.address}`,
              params: { path: effectiveLocation.address },
            })
          );
          break;
        } catch (err) {
          const appErr = toAppError(err);
          const authError =
            location.kind === "sftp" &&
            (appErr.code === "AUTH_REQUIRED" || appErr.code === "AUTH_FAILED");
          if (!authError || attempt >= 2) throw err;
          this.networkStatus = { ...this.networkStatus, [location.id]: "connecting" };
          const entered = await this.askSftpLogin(
            effectiveLocation,
            appErr.code === "AUTH_FAILED"
              ? "dialog.sftpAuthFailedTitle"
              : "dialog.sftpPasswordTitle"
          );
          if (entered === null) {
            // 使用者取消輸入：不顯示錯誤提示；
            // 只有驗證失敗的是系統憑證管理員中的密碼時才移除該已儲存密碼，
            // 避免使用者手動打錯密碼後取消，就清掉原本正確的已儲存密碼。
            if (cacheKey) {
              delete this.sessionPasswords[cacheKey];
              if (
                usingStoredPassword &&
                sftpAuthMethodOf(effectiveLocation) === "password"
              ) {
                await api.sftpDeletePassword(cacheKey).catch(() => {});
              }
            }
            this.clearNetworkStatus(location.id);
            return null;
          }
          const applied = await this.applySftpLogin(
            location,
            effectiveLocation,
            cacheKey,
            entered
          );
          effectiveLocation = applied.location;
          cacheKey = applied.cacheKey;
          pw = applied.password;
          usingStoredPassword = false;
        }
      }
      if (!mountPath) throw new Error("mount failed");
      if (cacheKey) await this.persistSftpCredential(effectiveLocation, cacheKey, pw);
      this.mountedNetworks = { ...this.mountedNetworks, [location.id]: mountPath };
      this.networkStatus = { ...this.networkStatus, [location.id]: "connected" };
      this.clearOfflineRootsFor(mountPath);
      this.toast("success", t("toast.mounted", { name: location.name }));
      if (navigate) {
        const tab = this.getActiveTab();
        if (tab) await this.navigate(tab, mountPath);
      }
      this.scheduleNetworkRecovery();
      return mountPath;
    } catch (err) {
      const appErr = toAppError(err);
      const authError =
        location.kind === "sftp" &&
        (appErr.code === "AUTH_REQUIRED" || appErr.code === "AUTH_FAILED");
      if (authError) {
        if (cacheKey) delete this.sessionPasswords[cacheKey];
        this.clearNetworkStatus(location.id);
        this.errorToast(err);
        return null;
      }
      this.networkStatus = { ...this.networkStatus, [location.id]: "offline" };
      const root = networkRoot(location.address);
      if (root) this.addOfflineRoot(root);
      this.scheduleNetworkRecovery();
      this.errorToast(err);
      return null;
    }
  }

  async unmountNetwork(location: NetworkLocation) {
    const mountPath = this.mountedNetworks[location.id];
    if (!mountPath) return;
    try {
      await api.unmountNetworkLocation(location, mountPath);
      const next = { ...this.mountedNetworks };
      delete next[location.id];
      this.mountedNetworks = next;
      const nextStatus = { ...this.networkStatus };
      delete nextStatus[location.id];
      this.networkStatus = nextStatus;
      this.scheduleNetworkRecovery();
      this.toast("info", t("toast.unmounted", { name: location.name }));
    } catch (err) {
      this.errorToast(err);
    }
  }

  async openNetworkLocation(location: NetworkLocation) {
    const status = this.networkStatus[location.id];
    if (status === "connecting") return;
    const mountPath = this.mountedNetworks[location.id];
    const tab = this.getActiveTab();
    if (mountPath && status !== "offline" && tab) {
      await this.navigate(tab, mountPath);
      return;
    }
    await this.mountNetwork(location, true);
  }

  // ---------- 網路位置狀態 ----------
  private addOfflineRoot(root: string) {
    if (!root || this.offlineNetRoots[root]) return;
    this.offlineNetRoots = { ...this.offlineNetRoots, [root]: true };
  }

  private clearOfflineRootsFor(path: string) {
    let changed = false;
    const next = { ...this.offlineNetRoots };
    for (const root of Object.keys(next)) {
      if (isPathUnder(path, root) || isPathUnder(root, path)) {
        delete next[root];
        changed = true;
      }
    }
    if (changed) this.offlineNetRoots = next;
  }

  private setNetworkStatusForPath(path: string, status: NetworkStatus) {
    const next = { ...this.networkStatus };
    let changed = false;
    for (const [id, mountPath] of Object.entries(this.mountedNetworks)) {
      if (
        (isPathUnder(path, mountPath) || isPathUnder(mountPath, path)) &&
        next[id] !== status
      ) {
        next[id] = status;
        changed = true;
      }
    }
    if (changed) this.networkStatus = next;
    this.scheduleNetworkRecovery();
  }

  markNetworkOffline(target: string) {
    this.addOfflineRoot(networkRoot(target));
    this.setNetworkStatusForPath(target, "offline");
    this.scheduleNetworkRecovery();
  }

  markNetworkReachable(path: string) {
    this.clearOfflineRootsFor(path);
    this.setNetworkStatusForPath(path, "connected");
  }

  /// 回傳造成 path 離線的網路根路徑；不在離線範圍內時回傳 null
  private findOfflineRoot(path: string): string | null {
    for (const root of Object.keys(this.offlineNetRoots)) {
      if (isPathUnder(path, root) || isPathUnder(root, path)) return root;
    }
    for (const [id, mountPath] of Object.entries(this.mountedNetworks)) {
      if (
        this.networkStatus[id] === "offline" &&
        (isPathUnder(path, mountPath) || isPathUnder(mountPath, path))
      ) {
        return mountPath;
      }
    }
    return null;
  }

  /// 離線網路位置上的寫入操作快速失敗並提示
  blockIfOffline(path: string): boolean {
    const root = this.findOfflineRoot(path);
    if (!root) return false;
    this.errorToast({
      code: "NETWORK_OFFLINE",
      message: "network location offline",
      params: { path: root },
    });
    return true;
  }

  private scheduleNetworkRecovery() {
    const hasOffline = Object.values(this.networkStatus).some((s) => s === "offline");
    if (!hasOffline) {
      if (this.networkRecoveryTimer) {
        clearTimeout(this.networkRecoveryTimer);
        this.networkRecoveryTimer = null;
      }
      return;
    }
    if (this.networkRecoveryTimer || this.networkProbeInFlight) return;
    this.networkRecoveryTimer = setTimeout(() => {
      this.networkRecoveryTimer = null;
      void this.probeOfflineNetworks();
    }, NETWORK_RECOVERY_INTERVAL_MS);
  }

  private async probeOfflineNetworks() {
    if (this.networkProbeInFlight) {
      this.scheduleNetworkRecovery();
      return;
    }
    const offlineIds = Object.entries(this.networkStatus)
      .filter(([, status]) => status === "offline")
      .map(([id]) => id);
    const offlineRoots = Object.keys(this.offlineNetRoots);
    if (offlineIds.length === 0 && offlineRoots.length === 0) return;

    this.networkProbeInFlight = true;
    try {
      for (const id of offlineIds) {
        if (this.networkStatus[id] !== "offline") continue;
        const location = this.networkLocations.find((item) => item.id === id);
        let mountPath = this.mountedNetworks[id];
        try {
          if (!mountPath) {
            if (!location) continue;
            const mountLocation = this.effectiveSftpLocation(location);
            const cachedPw =
              location.kind === "sftp"
                ? this.sessionPasswords[sftpCacheKey(mountLocation)]
                : undefined;
            mountPath = await withTimeout(
              api.mountNetworkLocation(mountLocation, cachedPw ? cachedPw : null),
              NETWORK_PROBE_TIMEOUT_MS,
              () => ({ code: "NETWORK_OFFLINE", message: "probe timeout" })
            );
            this.mountedNetworks = { ...this.mountedNetworks, [id]: mountPath };
          } else {
            await withTimeout(
              api.listDir(mountPath, { size: false, modified: false }),
              NETWORK_PROBE_TIMEOUT_MS,
              () => ({ code: "NETWORK_OFFLINE", message: "probe timeout" })
            );
          }
          this.markNetworkReachable(mountPath);
          await this.reloadTabsUnder(mountPath);
          if (location) {
            this.toast("success", t("toast.reconnected", { name: location.name }));
          }
        } catch {
          // 仍未恢復，維持離線狀態
        }
      }
      const locationRoots = offlineIds
        .map((id) => {
          const loc = this.networkLocations.find((item) => item.id === id);
          return loc ? networkRoot(loc.address) : "";
        })
        .filter(Boolean);
      for (const root of Object.keys(this.offlineNetRoots)) {
        if (!this.offlineNetRoots[root]) continue;
        // 已由 network location 分支探測過的根不重複探測
        if (locationRoots.some((lr) => isPathUnder(root, lr) || isPathUnder(lr, root))) continue;
        try {
          await withTimeout(
            api.listDir(root, { size: false, modified: false }),
            NETWORK_PROBE_TIMEOUT_MS,
            () => ({ code: "NETWORK_OFFLINE", message: "probe timeout" })
          );
          this.markNetworkReachable(root);
          await this.reloadTabsUnder(root);
        } catch {
          // 仍未恢復
        }
      }
    } finally {
      this.networkProbeInFlight = false;
      this.scheduleNetworkRecovery();
    }
  }

  private async reloadTabsUnder(root: string) {
    const tasks: Promise<unknown>[] = [];
    for (const pane of this.panes) {
      for (const tab of pane.tabs) {
        if (tab.listing && isPathUnder(tab.path, root)) {
          tasks.push(
            this.loadTab(tab, tab.path, { history: "none", silent: true, keepSelection: true })
          );
        }
      }
    }
    await Promise.all(tasks);
  }

  // ---------- 右鍵選單 ----------
  showContextMenu(event: MouseEvent, items: MenuItem[]) {
    const menuWidth = 240;
    const estimatedHeight = Math.min(480, items.length * 34 + 16);
    const x = Math.max(4, Math.min(event.clientX, window.innerWidth - menuWidth - 4));
    const y = Math.max(4, Math.min(event.clientY, window.innerHeight - estimatedHeight - 4));
    this.contextMenu = { x, y, items };
  }

  closeContextMenu() {
    this.contextMenu = null;
  }

  private buildOpenWithItems(targets: DirEntryInfo[], isDir: boolean): MenuItem[] {
    const items: MenuItem[] = [];
    const paths = targets.map((item) => item.path);
    const fileTargets = targets.filter((item) => !item.isDir);
    const primaryFile = fileTargets[0];
    const defaultKey = primaryFile ? defaultKeyForExtension(primaryFile.extension) : null;
    const defaultId = defaultKey ? this.openWithDefaults[defaultKey] : undefined;
    let availableCount = 0;
    const defaultCandidates: Launcher[] = [];
    for (const launcher of this.launchers) {
      if (!launcher.available || launcher.kind === "terminal") continue;
      availableCount += 1;
      defaultCandidates.push(launcher);
      const isDefault = launcher.id === defaultId;
      items.push({
        label: launcher.name + (isDefault ? t("context.defaultSuffix") : ""),
        icon: launcher.icon ?? "code",
        // 只開啟一次，不會默默改掉雙擊預設程式
        action: () => void this.openWith(launcher.id, paths),
      });
    }
    if (defaultCandidates.length > 0 && fileTargets.length > 0) {
      items.push({
        type: "submenu",
        label: t("context.setDefaultOpenWith"),
        items: defaultCandidates.map((launcher) => ({
          label: launcher.name + (launcher.id === defaultId ? t("context.defaultSuffix") : ""),
          icon: launcher.icon ?? "code",
          action: () => this.setDefaultLauncherForTargets(launcher.id, targets),
        })),
      });
    }
    if (items.length > 0) items.push({ type: "separator" });
    if (isDir && paths[0]) {
      // 目錄常用：在終端機開啟
      items.push({
        label: t("context.openInTerminal"),
        icon: "terminal",
        action: () => void this.openInTerminal(paths[0]),
      });
    }
    if (defaultKey && defaultId) {
      const launcher = this.launchers.find((item) => item.id === defaultId);
      items.push({
        label: t("context.clearDefaultOpenWith", { name: launcher?.name ?? defaultId }),
        icon: "x",
        action: () => this.clearDefaultLauncher(primaryFile?.extension),
      });
    }
    if (availableCount === 0) {
      items.push({
        label: t("context.noLaunchers"),
        icon: "external",
        disabled: true,
        action: () => {},
      });
    }
    items.push({
      label: t("context.manageLaunchers"),
      icon: "settings",
      action: () => {
        this.dialog = { type: "launchers" };
      },
    });
    return items;
  }

  openEntryContextMenu(event: MouseEvent, paneId: string, tab: PaneTab, entry: DirEntryInfo) {
    event.preventDefault();
    if (this.mode === "phone") return;
    event.stopPropagation();
    this.activatePane(paneId);
    if (!tab.selection.includes(entry.path)) {
      this.selectEntry(paneId, tab, entry);
    }
    const entries = this.getDisplayEntries(tab);
    const selectedPaths = tab.selection.length > 0 ? tab.selection : [entry.path];
    const byPath = new Map(entries.map((item) => [item.path, item]));
    const targets = selectedPaths
      .map((p) => byPath.get(p))
      .filter((item): item is DirEntryInfo => Boolean(item));
    const primary = targets[0] ?? entry;
    const mod = modKeyLabel();

    // 「電腦」檢視中的磁碟：只提供開啟、在檔案總管中顯示與屬性，不提供改名／刪除等操作
    if (isDriveList(tab)) {
      const items: MenuItem[] = [
        {
          label: t("context.open"),
          icon: "hard-drive",
          action: () => void this.openEntry(tab, entry),
        },
        {
          label: t("context.revealInFileManager"),
          icon: "folder-open",
          action: () => void this.reveal(entry.path),
        },
        { type: "separator" },
        this.fileUsersMenuItem([entry.path]),
        {
          label: t("context.properties"),
          icon: "info",
          action: () => {
            this.dialog = { type: "properties", paths: [entry.path] };
          },
        },
      ];
      this.showContextMenu(event, items);
      return;
    }

    const items: MenuItem[] = [];
    if (targets.length === 1 && primary.isDir) {
      items.push({
        label: t("context.open"),
        icon: "folder",
        action: () => void this.openEntry(tab, primary),
      });
      items.push({
        label: t("context.openInTerminal"),
        icon: "terminal",
        action: () => void this.openInTerminal(primary.path),
      });
    } else {
      items.push({
        label: t("context.open"),
        icon: "file",
        action: () => {
          for (const target of targets.length > 0 ? targets : [entry]) {
            void this.openEntry(tab, target);
          }
        },
      });
    }
    items.push({
      type: "submenu",
      label: t("context.openWith"),
      icon: "external",
      items: this.buildOpenWithItems(targets.length > 0 ? targets : [primary], primary.isDir),
    });
    if (isWindows()) {
      const clickX = event.clientX;
      const clickY = event.clientY;
      // 多選時把全部選取路徑一起送給 Windows 原生選單（選幾個就送幾個）
      const shellPaths =
        targets.length > 0 ? targets.map((target) => target.path) : [entry.path];
      items.push({
        label: t("context.windowsShellMenu"),
        icon: "settings",
        action: () => {
          // 等自訂選單關閉後再叫出 Windows 原生選單
          window.setTimeout(() => {
            void api
              .showWindowsShellMenu(shellPaths, clickX, clickY)
              .catch((err) => this.errorToast(err));
          }, 30);
        },
      });
    }
    if (
      targets.length === 2 &&
      targets.every((target) => !target.isDir)
    ) {
      items.push({
        label: t("context.compareFiles"),
        icon: "compare",
        action: () => {
          this.dialog = {
            type: "compare",
            pathA: targets[0].path,
            pathB: targets[1].path,
          };
        },
      });
    }
    items.push({
      label: t("context.revealInFileManager"),
      icon: "folder-open",
      action: () => void this.reveal(primary.path),
    });
    // 分享給手機：只分享最後右鍵點到的目錄，多選集合不參與；檔案不顯示。
    if (entry.isDir) items.push(this.phoneShareMenuItem(entry.path));
    items.push(this.fileUsersMenuItem([...selectedPaths]));
    items.push({ type: "separator" });

    if (targets.length === 1 && !primary.isDir) {
      items.push({
        label: t("context.preview"),
        icon: "eye",
        shortcut: "Space",
        action: () => {
          this.dialog = { type: "preview", path: primary.path, name: primary.name };
        },
      });
    }
    items.push({
      label: t("context.copy"),
      icon: "copy",
      shortcut: `${mod}C`,
      action: () => this.setClipboard("copy", selectedPaths),
    });
    items.push({
      label: t("context.cut"),
      icon: "cut",
      shortcut: `${mod}X`,
      action: () => this.setClipboard("cut", selectedPaths),
    });
    items.push({
      label: t("context.copyPath"),
      icon: "clipboard",
      action: () => void this.copyPaths(selectedPaths),
    });
    if (targets.length === 1) {
      items.push({
        label: t("context.rename"),
        icon: "edit",
        shortcut: "F2",
        action: () => void this.renameEntry(tab, primary),
      });
    }
    if (
      selectedPaths.length > 0 &&
      selectedPaths.every((path) => supportsPosixPermissions(path))
    ) {
      items.push({
        label: t("context.changePermissions"),
        icon: "lock",
        action: () => this.openPermissions([...selectedPaths]),
      });
    }
    items.push({ type: "separator" });
    const allNetwork =
      selectedPaths.length > 0 && selectedPaths.every((p) => isNetworkPath(p));
    if (allNetwork) {
      // 網路位置沒有回收桶，選單直接顯示「永久刪除」，避免出現無效的「移至回收桶」
      items.push({
        label: t("context.deletePermanent"),
        icon: "trash",
        danger: true,
        shortcut: "Delete",
        action: () => void this.deleteEntries(tab, selectedPaths, true),
      });
    } else {
      items.push({
        label: t("context.delete"),
        icon: "trash",
        danger: true,
        shortcut: "Delete",
        action: () => void this.deleteEntries(tab, selectedPaths, false),
      });
      items.push({
        label: t("context.deletePermanent"),
        icon: "trash",
        danger: true,
        shortcut: "Shift+Delete",
        action: () => void this.deleteEntries(tab, selectedPaths, true),
      });
    }
    items.push({ type: "separator" });
    items.push({
      label: t("context.properties"),
      icon: "info",
      action: () => {
        this.dialog = { type: "properties", paths: [...selectedPaths] };
      },
    });
    this.showContextMenu(event, items);
  }

  openBlankContextMenu(event: MouseEvent, paneId: string, tab: PaneTab) {
    event.preventDefault();
    if (this.mode === "phone") return;
    event.stopPropagation();
    this.activatePane(paneId);
    const mod = modKeyLabel();
    if (isComputerPath(tab.path)) {
      const items: MenuItem[] = [
        {
          label: t("context.newTabHere"),
          icon: "plus",
          action: () => void this.newTab(paneId, tab.path),
        },
        { type: "separator" },
        {
          label: t("context.refresh"),
          icon: "refresh",
          shortcut: "F5",
          action: () => void this.refreshTab(tab),
        },
        {
          label: t("context.selectAll"),
          icon: "check-square",
          shortcut: `${mod}A`,
          action: () => this.selectAll(paneId),
        },
        { type: "separator" },
        {
          label: t("context.manageLaunchers"),
          icon: "settings",
          action: () => {
            this.dialog = { type: "launchers" };
          },
        },
      ];
      this.showContextMenu(event, items);
      return;
    }
    const items: MenuItem[] = [
      {
        label: t("context.newFolder"),
        icon: "folder-plus",
        shortcut: `${mod}Shift+N`,
        action: () => void this.newFolder(paneId),
      },
      {
        label: t("context.newFile"),
        icon: "file-plus",
        action: () => void this.newFile(paneId),
      },
      {
        label: t("context.paste"),
        icon: "clipboard",
        shortcut: `${mod}V`,
        action: () => void this.paste(paneId),
      },
      { type: "separator" },
      {
        label: t("context.newTabHere"),
        icon: "plus",
        action: () => void this.newTab(paneId, tab.path),
      },
      {
        label: t("context.openInTerminal"),
        icon: "terminal",
        action: () => void this.openInTerminal(tab.path),
      },
      // 開啟方式：對象是目前目錄，子選單與資料夾右鍵一致；
      // 虛擬遠端目錄（SFTP／SMB URL／WebDAV）隱藏，不誤開本機同名路徑
      ...((): MenuItem[] => {
        const target = blankOpenWithTarget(tab.path);
        if (!target) return [];
        return [
          {
            type: "submenu",
            label: t("context.openWith"),
            icon: "external",
            items: this.buildOpenWithItems([target], true),
          },
        ];
      })(),
      {
        label: t("context.revealInFileManager"),
        icon: "folder-open",
        action: () => void this.reveal(tab.path),
      },
      this.phoneShareMenuItem(tab.path),
      this.fileUsersMenuItem([tab.path]),
      ...(isWindows()
        ? [
            {
              label: t("context.windowsShellMenu"),
              icon: "settings",
              action: () => {
                const clickX = event.clientX;
                const clickY = event.clientY;
                window.setTimeout(() => {
                  void api
                    .showWindowsShellMenu([tab.path], clickX, clickY)
                    .catch((err) => this.errorToast(err));
                }, 30);
              },
            } satisfies MenuItem,
          ]
        : []),
      {
        label: t("context.refresh"),
        icon: "refresh",
        shortcut: "F5",
        action: () => void this.refreshTab(tab),
      },
      {
        label: t("context.selectAll"),
        icon: "check-square",
        shortcut: `${mod}A`,
        action: () => this.selectAll(paneId),
      },
      this.buildSortMenu(tab),
      { type: "separator" },
      {
        label: t("context.properties"),
        icon: "info",
        action: () => this.openProperties(tab.path),
      },
      {
        label: t("context.manageLaunchers"),
        icon: "settings",
        action: () => {
          this.dialog = { type: "launchers" };
        },
      },
    ];
    this.showContextMenu(event, items);
  }

  /// 空白處右鍵選單的「排序方式」子選單：單選目前排序欄位，並可切換遞增／遞減
  private buildSortMenu(tab: PaneTab): MenuItem {
    const keys: ColumnKey[] = ["name"];
    // 進階搜尋結果會多出「目錄」欄，排序時也提供對應選項
    if (tab.search) keys.push("dir");
    keys.push("size", "modified", "type");
    const items: MenuItem[] = keys.map((key) => ({
      label: this.sortFieldLabel(key),
      checked: tab.sortKey === key,
      action: () => this.setSortKey(tab, key),
    }));
    items.push({ type: "separator" });
    items.push({
      label: t("list.sortAsc"),
      checked: tab.sortDir === "asc",
      action: () => this.setSortDir(tab, "asc"),
    });
    items.push({
      label: t("list.sortDesc"),
      checked: tab.sortDir === "desc",
      action: () => this.setSortDir(tab, "desc"),
    });
    return {
      type: "submenu",
      label: t("context.sortBy"),
      icon: "sort",
      items,
    };
  }

  // ---------- 對話框 ----------
  closeDialog() {
    if (!this.dialog) return;
    const type = this.dialog.type;
    this.dialog = null;
    if (type === "confirm") this.confirmResolver?.(false);
    if (type === "prompt") this.promptResolver?.(null);
    if (type === "sftpLogin") this.sftpLoginResolver?.(null);
    if (type === "conflict") this.conflictResolver?.(null);
    this.confirmResolver = null;
    this.promptResolver = null;
    this.sftpLoginResolver = null;
    this.conflictResolver = null;
  }

  /// 開啟新對話框前，先讓尚未關閉的舊對話框 Promise 以取消結束，避免永遠 pending
  private settlePendingDialogs() {
    const confirm = this.confirmResolver;
    const prompt = this.promptResolver;
    const sftpLogin = this.sftpLoginResolver;
    const conflict = this.conflictResolver;
    this.confirmResolver = null;
    this.promptResolver = null;
    this.sftpLoginResolver = null;
    this.conflictResolver = null;
    confirm?.(false);
    prompt?.(null);
    sftpLogin?.(null);
    conflict?.(null);
  }

  confirm(opts: { title: string; message: string; confirmLabel?: string; danger?: boolean }) {
    return new Promise<boolean>((resolve) => {
      this.settlePendingDialogs();
      this.confirmResolver = resolve;
      this.dialog = { type: "confirm", ...opts };
    });
  }

  resolveConfirm(value: boolean) {
    const resolver = this.confirmResolver;
    this.confirmResolver = null;
    this.dialog = null;
    resolver?.(value);
  }

  prompt(opts: {
    title: string;
    initial: string;
    placeholder?: string;
    confirmLabel?: string;
    password?: boolean;
    allowEmpty?: boolean;
  }) {
    return new Promise<string | null>((resolve) => {
      this.settlePendingDialogs();
      this.promptResolver = (value) => resolve(typeof value === "string" ? value : null);
      this.dialog = { type: "prompt", ...opts };
    });
  }

  resolveSftpLogin(value: SftpLoginResult | null) {
    const resolver = this.sftpLoginResolver;
    this.sftpLoginResolver = null;
    this.dialog = null;
    resolver?.(value);
  }

  resolvePrompt(value: string | null) {
    const resolver = this.promptResolver;
    this.promptResolver = null;
    this.dialog = null;
    resolver?.(value);
  }

  requestConflict(
    conflicts: ConflictInfo[],
    sources: string[],
    destDir: string,
    kind: "copy" | "move"
  ) {
    return new Promise<ConflictPolicy | null>((resolve) => {
      this.settlePendingDialogs();
      this.conflictResolver = resolve;
      this.dialog = { type: "conflict", conflicts, sources, destDir, kind };
    });
  }

  resolveConflict(policy: ConflictPolicy | null) {
    const resolver = this.conflictResolver;
    this.conflictResolver = null;
    this.dialog = null;
    resolver?.(policy);
  }

  openProperties(paths: string | string[]) {
    const list = (Array.isArray(paths) ? paths : [paths]).filter(
      (path) => path && !isComputerPath(path)
    );
    if (list.length === 0) return;
    this.dialog = { type: "properties", paths: list };
  }

  openPermissions(paths: string[]) {
    this.dialog = { type: "permissions", paths };
  }

  /// 「誰正在使用」：遠端虛擬路徑（SFTP／SMB URL／電腦檢視）不掃描本機同名路徑
  openFileUsers(paths: string[]) {
    if (paths.length === 0) return;
    if (paths.some((path) => /^(?:sftp|smb|webdav|computer):\/\//i.test(path.trim()))) {
      this.toast("error", t("toast.fileUsersRemoteUnsupported"), 6000);
      return;
    }
    this.dialog = { type: "fileUsers", paths: [...paths] };
  }

  openPhoneShare(path: string) {
    // UNC 只在 Windows 是遠端路徑；Unix 的 // 仍是本機路徑。
    if (
      /^(?:sftp|smb|webdav|computer):\/\//i.test(path.trim()) ||
      (isWindows() && isNetworkPath(path))
    ) {
      this.toast("error", t("toast.phoneShareRemoteUnsupported"), 6000);
      return;
    }
    this.dialog = { type: "phoneShare", path };
  }

  private phoneShareMenuItem(path: string): MenuItem {
    return {
      label: t("context.shareToPhone"),
      icon: "smartphone",
      action: () => this.openPhoneShare(path),
    };
  }

  /// 手機模式上傳到目前目錄；逐檔上傳、同名由後端加序號，完成後刷新。
  async uploadPhoneFiles(
    files: File[],
    onProgress?: (name: string, loaded: number, total: number) => void
  ) {
    const tab = this.getActiveTab();
    if (!tab || files.length === 0) return;
    // 上傳期間使用者可能切目錄；整批固定上傳到按下上傳時的目錄。
    const dir = tab.path;
    for (const file of files) {
      try {
        const saved = await api.phoneUpload(dir, file, (loaded, total) =>
          onProgress?.(file.name, loaded, total)
        );
        this.toast("success", t("toast.phoneUploadDone", { name: saved.name }));
      } catch {
        this.toast("error", t("toast.phoneUploadFailed", { name: file.name }), 6000);
      }
    }
    if (tab.path === dir) await this.reloadTab(tab);
  }

  private fileUsersMenuItem(paths: string[]): MenuItem {
    return {
      label: t(isWindows() ? "context.fileUsersWindows" : "context.fileUsersUnix"),
      icon: "unlock",
      action: () => this.openFileUsers(paths),
    };
  }

  // ---------- 提示訊息 ----------
  toast(kind: Toast["kind"], message: string, timeout = 4500) {
    const id = newId("toast");
    this.toasts.push({ id, kind, message });
    setTimeout(() => this.dismissToast(id), timeout);
  }

  dismissToast(id: string) {
    this.toasts = this.toasts.filter((item) => item.id !== id);
  }

  errorToast(err: unknown) {
    const appErr = toAppError(err);
    const message = translateError(appErr, (key, options) => t(key, options?.values));
    this.toast("error", message, 6000);
  }

  // ---------- 語言與設定 ----------
  async changeLocale(localeId: string, persist = true) {
    if (!SUPPORTED_LOCALES.some((item) => item.id === localeId)) return;
    try {
      await ensureLocaleLoaded(localeId);
      await locale.set(localeId);
      this.locale = localeId;
      if (typeof document !== "undefined") document.documentElement.lang = localeId;
      if (persist) this.saveSoon();
    } catch {
      // keep current locale
    }
  }

  saveSoon() {
    if (!this.ready || this.mode === "phone") return;
    if (this.saveTimer) clearTimeout(this.saveTimer);
    this.saveTimer = setTimeout(() => void this.saveNow(), 400);
  }

  async saveNow() {
    if (!this.ready || this.mode === "phone") return;
    const settings: Record<string, unknown> = {
      locale: this.locale,
      layout: this.layout,
      showHidden: this.showHidden,
      sidebarOpen: this.sidebarOpen,
      sidebarWidth: this.sidebarWidth,
      sidebarCollapsed: this.sidebarCollapsed,
      viewMode: this.viewMode,
      theme: this.theme,
      visibleColumns: this.visibleColumns,
      columnWidths: this.columnWidths,
      autoPreview: this.autoPreview,
      visualEffects: this.visualEffects,
      previewPanelSize: this.previewPanelSize,
      layoutSizing: this.layoutSizing,
      openWithDefaults: this.openWithDefaults,
      snapshots: this.snapshots,
      shellPanelOpen: this.shellPanelOpen,
      shellPanelHeight: this.shellPanelHeight,
      shellDefaultProfile: this.shellDefaultProfile,
      shellCopyOnSelect: this.shellCopyOnSelect,
      shellCopyOnSelectDefaultOffV1: this.shellCopyOnSelectDefaultOffV1,
      shellFontSize: this.shellFontSize,
      panes: this.panes.map((pane) => {
        const activeIndex = Math.max(
          0,
          pane.tabs.findIndex((tab) => tab.id === pane.activeTabId)
        );
        return {
          activeIndex,
          tabs: pane.tabs.map((tab) => ({
            path: tab.pendingPath ?? tab.path,
            sortKey: tab.sortKey,
            sortDir: tab.sortDir,
            history: [...tab.history],
            historyIndex: tab.historyIndex,
          })),
        };
      }),
      activePane: Math.max(
        0,
        this.visiblePanes().findIndex((pane) => pane.id === this.activePaneId)
      ),
      // 保留舊版欄位，方便降級回舊版本時仍能還原各窗格作用中的分頁
      panePaths: this.panes.map((pane) => this.getActiveTabByPane(pane)?.path ?? ""),
    };
    try {
      await api.saveSettings(settings);
    } catch {
      // ignore persistence errors
    }
  }

  // ---------- 監控與磁碟空間 ----------
  syncWatchers() {
    if (this.mode === "phone") return;
    const desired = new Set<string>();
    if (this.ready) {
      for (const pane of this.visiblePanes()) {
        const tab = this.getActiveTabByPane(pane);
        // 網路位置不掛 watcher（後端也會略過），避免中斷時阻塞；「電腦」為虛擬檢視不監控
        if (tab?.path && tab.listing && !isNetworkPath(tab.path) && !isComputerPath(tab.path)) {
          desired.add(tab.path);
        }
      }
    }
    for (const path of [...this.watchedPaths]) {
      if (!desired.has(path)) {
        this.watchedPaths.delete(path);
        void api.unwatchDir(path).catch(() => {});
      }
    }
    for (const path of desired) {
      if (!this.watchedPaths.has(path)) {
        this.watchedPaths.add(path);
        api.watchDir(path).catch(() => {
          this.watchedPaths.delete(path);
        });
      }
    }
  }

  private onDirChanged(path: string) {
    const existing = this.refreshTimers.get(path);
    if (existing) clearTimeout(existing);
    const timer = setTimeout(async () => {
      this.refreshTimers.delete(path);
      const tasks: Promise<unknown>[] = [];
      for (const pane of this.panes) {
        for (const tab of pane.tabs) {
          if (tab.path === path && tab.listing) {
            tasks.push(
              this.loadTab(tab, tab.path, { history: "none", silent: true, keepSelection: true })
            );
          }
        }
      }
      await Promise.all(tasks);
    }, 180);
    this.refreshTimers.set(path, timer);
  }

  updateDiskSpace() {
    if (this.mode === "phone") return;
    if (this.diskTimer) clearTimeout(this.diskTimer);
    this.diskTimer = setTimeout(async () => {
      const tab = this.getActiveTab();
      if (!tab?.path) return;
      if (isComputerPath(tab.path) || isNetworkPath(tab.path)) {
        this.diskSpace = null;
        return;
      }
      try {
        this.diskSpace = await api.diskSpace(tab.path);
      } catch {
        this.diskSpace = null;
      }
    }, 220);
  }

  // ---------- 其他 ----------
  onTabChanged() {
    this.syncWatchers();
    this.saveSoon();
    this.updateDiskSpace();
  }

  setEditingAddress(value: boolean) {
    this.editingAddress = value;
    if (!value) this.editingPaneId = null;
  }

  dispose() {
    for (const unlisten of this.unlisteners) unlisten();
    this.unlisteners = [];
    if (this.saveTimer) {
      clearTimeout(this.saveTimer);
      this.saveTimer = null;
    }
    if (this.networkRecoveryTimer) {
      clearTimeout(this.networkRecoveryTimer);
      this.networkRecoveryTimer = null;
    }
    if (this.diskTimer) {
      clearTimeout(this.diskTimer);
      this.diskTimer = null;
    }
    for (const timer of this.refreshTimers.values()) clearTimeout(timer);
    this.refreshTimers.clear();
    if (this.systemThemeQuery && this.systemThemeHandler) {
      this.systemThemeQuery.removeEventListener("change", this.systemThemeHandler);
      this.systemThemeQuery = null;
      this.systemThemeHandler = null;
    }
  }
}

export const THEME_IDS: ThemeId[] = [
  "system",
  "light",
  "dark",
  "midnight",
  "forest",
  "nord",
  "sepia",
  "sakura",
  "ocean",
  "lavender",
  "amoled",
  "sunset",
];

export const app = new AppState();

/// 「電腦」檢視且非搜尋結果，列表內容為磁碟機
function isDriveList(tab: PaneTab): boolean {
  return isComputerPath(tab.path) && !tab.search;
}

export function searchRootLabel(root: string): string {
  if (isComputerPath(root)) return t("sidebar.computer");
  return basename(root) || root;
}

export function titleForTab(tab: PaneTab): string {
  if (tab.search) return `${t("toolbar.searchBanner", { root: searchRootLabel(tab.search.root), query: tab.search.query })}`;
  if (isComputerPath(tab.path)) return t("sidebar.computer");
  const driveName = app.driveLabelForRootPath(tab.path);
  if (driveName) return driveName;
  const name = basename(tab.path);
  return name || tab.path || t("app.name");
}

export function entryName(path: string): string {
  return basename(path);
}

export function failureText(failure: Failure): string {
  return translateError({ code: failure.code, message: failure.message }, (key, options) => t(key, options?.values));
}

export type { AppError, FileInfo };
