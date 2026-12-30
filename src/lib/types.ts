export type AppError = {
  code: string;
  message: string;
  params?: Record<string, unknown>;
};

export type DirEntryInfo = {
  name: string;
  path: string;
  isDir: boolean;
  isSymlink: boolean;
  isHidden: boolean;
  size: number;
  modified: number | null;
  extension: string | null;
};

export type DirListing = {
  path: string;
  parent: string | null;
  entries: DirEntryInfo[];
  truncated: boolean;
};

// listing 用 class 包裝：Svelte $state 深層 proxy 只代理 plain object/array，
// class instance 原樣保留，3 萬筆 entries 不會逐欄建立 reactive source。
// listing 本身不可變（重載換新物件），不需要深層響應。
export class DirListingData implements DirListing {
  path: string;
  parent: string | null;
  entries: DirEntryInfo[];
  truncated: boolean;
  constructor(listing: DirListing) {
    this.path = listing.path;
    this.parent = listing.parent;
    this.entries = listing.entries;
    this.truncated = listing.truncated;
  }
}

export type SystemDirs = {
  home: string;
  desktop: string | null;
  documents: string | null;
  downloads: string | null;
  pictures: string | null;
  music: string | null;
  videos: string | null;
};

export type DriveInfo = {
  name: string;
  path: string;
  fileSystem: string;
  totalSpace: number;
  availableSpace: number;
  isRemovable: boolean;
  isSystem: boolean;
};

export type DiskSpace = {
  total: number;
  available: number;
  mountPoint: string;
};

export type FileInfo = {
  name: string;
  path: string;
  isDir: boolean;
  isSymlink: boolean;
  isHidden: boolean;
  size: number;
  created: number | null;
  modified: number | null;
  accessed: number | null;
  readonly: boolean;
  extension: string | null;
  mode?: string | null;
  linkTarget?: string | null;
};

export type ConflictInfo = {
  name: string;
  destPath: string;
  isDir: boolean;
};

export type Failure = {
  path: string;
  code: string;
  message: string;
};

export type OpResult = {
  succeeded: string[];
  destinations: string[];
  skipped: string[];
  failed: Failure[];
  cancelled: boolean;
};

export type OpProgress = {
  opId: string;
  kind: string;
  current: number;
  total: number;
  currentFile: string;
  bytesDone: number;
  bytesTotal: number;
  done: boolean;
};

export type SearchOptions = {
  includeHidden: boolean;
  caseSensitive: boolean;
  maxResults: number;
};

export type SearchBatch = {
  searchId: string;
  entries: DirEntryInfo[];
};

export type SearchDone = {
  searchId: string;
  total: number;
  cancelled: boolean;
  error?: string;
};

export type PreviewData = {
  kind: "text" | "image" | "video" | "audio" | "pdf" | "docx" | "xlsx" | "pptx" | "none";
  content?: string;
  dataUrl?: string;
  size: number;
  truncated: boolean;
};

export type DirStats = {
  files: number;
  folders: number;
  size: number;
  incomplete?: boolean;
};

export type PropertiesInfo = {
  items: FileInfo[];
  selectedFiles: number;
  selectedFolders: number;
  location: string | null;
  errors: Failure[];
};

export type PropertiesStats = {
  containedFiles: number;
  containedFolders: number;
  totalSize: number;
  incomplete: boolean;
  cancelled: boolean;
  errors: Failure[];
};

export type PropertiesProgress = {
  opId: string;
  processedRoots: number;
  totalRoots: number;
  containedFiles: number;
  containedFolders: number;
  totalSize: number;
};

export type Launcher = {
  id: string;
  name: string;
  kind: "editor" | "terminal" | "custom";
  program: string;
  args: string[];
  builtin: boolean;
  available: boolean;
  icon: string | null;
};

export type LauncherInput = {
  id?: string | null;
  name: string;
  program: string;
  args: string[];
  icon?: string | null;
};

export type SftpAuthMethod = "password" | "key";

export type NetworkLocation = {
  id: string;
  name: string;
  kind: "smb" | "webdav" | "sftp";
  address: string;
  username?: string | null;
  authMethod?: SftpAuthMethod | null;
  keyPath?: string | null;
  rememberPassword?: boolean | null;
};

export type NetworkLocationInput = {
  id?: string | null;
  name: string;
  kind: "smb" | "webdav" | "sftp";
  address: string;
  username?: string | null;
  authMethod?: SftpAuthMethod | null;
  keyPath?: string | null;
  rememberPassword?: boolean | null;
};

export type SftpLoginResult = {
  username: string;
  authMethod: SftpAuthMethod;
  password: string;
  keyPath: string;
  rememberPassword: boolean;
};

export type ViewMode = "list" | "grid";
export interface ClipboardFiles {
  paths: string[];
  cut: boolean;
}

export interface ClipboardVirtualEntry {
  name: string;
  relativePath: string;
  isDir: boolean;
  size: number | null;
}

export interface ClipboardInspection {
  kind: "paths" | "virtual" | "none";
  paths: string[];
  cut: boolean;
  entries: ClipboardVirtualEntry[];
  conflicts: ConflictInfo[];
  sequence: number | null;
  totalBytes: number;
  hasFileData: boolean;
}

export interface ClipboardWriteResult {
  entryCount: number;
  virtualAvailable: boolean;
  warning: string | null;
}

export type ThemeId =
  | "system"
  | "light"
  | "dark"
  | "midnight"
  | "forest"
  | "nord"
  | "sepia"
  | "sakura"
  | "ocean"
  | "lavender"
  | "amoled"
  | "sunset";

export type ColumnKey = "name" | "dir" | "size" | "modified" | "type";

export type ColumnWidths = Record<ColumnKey, number>;

export type ListFields = {
  size: boolean;
  modified: boolean;
};

export type LayoutSizing = {
  cols: number[];
  rows: number[];
};

export type RenameState = {
  tabId: string;
  path: string;
};

export type DiffLine = {
  kind: "equal" | "add" | "del";
  text: string;
  aLine?: number;
  bLine?: number;
};

export type CompareResult = {
  same: boolean;
  binary: boolean;
  sizeA: number;
  sizeB: number;
  truncated: boolean;
  lines: DiffLine[];
};

export type UndoAction =
  | { kind: "rename"; from: string; to: string }
  | { kind: "mkdir"; path: string }
  | { kind: "create"; path: string }
  | { kind: "copy"; destinations: string[] }
  | { kind: "move"; items: { from: string; to: string }[] };

export type SortKey = "name" | "dir" | "size" | "modified" | "type";
export type SortDir = "asc" | "desc";

export type LayoutPreset = "1" | "2v" | "2h" | "3v" | "4v" | "4grid";

export type SearchState = {
  id: string;
  root: string;
  query: string;
  results: DirEntryInfo[];
  running: boolean;
  total: number;
  cancelled: boolean;
  done: boolean;
  error: string | null;
};

export type PaneTab = {
  id: string;
  path: string;
  address: string;
  listing: DirListing | null;
  loading: boolean;
  error: AppError | null;
  selection: string[];
  focusPath: string | null;
  anchorPath: string | null;
  sortKey: SortKey;
  sortDir: SortDir;
  history: string[];
  historyIndex: number;
  filter: string;
  search: SearchState | null;
  loadSeq: number;
  /// 正在連線中的網路路徑（載入完成前 tab.path 仍是舊路徑）
  pendingNetworkPath?: string | null;
  /// 正在載入的目標路徑（載入完成前 tab.path 仍是舊路徑）
  pendingPath?: string | null;
  /// 快照還原後、此分頁首次載入時要重新執行的進階搜尋關鍵字
  pendingSearchQuery?: string | null;
};

export type Pane = {
  id: string;
  tabs: PaneTab[];
  activeTabId: string;
};

export type ClipboardState = {
  mode: "copy" | "cut";
  paths: string[];
};

/// 快照裡單一分頁的狀態（不含目錄內容與選取，還原時重新載入）
export type SnapshotTab = {
  path: string;
  sortKey: SortKey;
  sortDir: SortDir;
  history: string[];
  historyIndex: number;
  filter: string;
  /// 進階搜尋關鍵字；還原後重新搜尋，null 表示一般目錄檢視
  searchQuery: string | null;
};

export type SnapshotPane = {
  activeIndex: number;
  tabs: SnapshotTab[];
};

/// 使用者手動建立的工作狀態快照：版面＋各窗格分頁，還原時整組套用。
/// 之後的變更不會自動寫回快照，要更新需明確覆蓋。
export type WorkspaceSnapshot = {
  id: string;
  name: string;
  createdAt: number;
  updatedAt: number;
  layout: LayoutPreset;
  activePane: number;
  viewMode: ViewMode;
  showHidden: boolean;
  sidebarOpen: boolean;
  sidebarWidth: number;
  layoutSizing: Record<string, LayoutSizing>;
  panes: SnapshotPane[];
};

export type Toast = {
  id: string;
  kind: "info" | "success" | "error";
  message: string;
};

export type Operation = {
  opId: string;
  kind: "copy" | "move" | "delete";
  current: number;
  total: number;
  currentFile: string;
  bytesDone: number;
  bytesTotal: number;
};

export type MenuItem =
  | {
      type?: "item";
      label: string;
      icon?: string;
      danger?: boolean;
      disabled?: boolean;
      shortcut?: string;
      /// 單選選項的勾選狀態（例如排序方式）；undefined 時不顯示勾選欄
      checked?: boolean;
      action: () => void;
      submenu?: undefined;
    }
  | {
      type: "submenu";
      label: string;
      icon?: string;
      items: MenuItem[];
      disabled?: boolean;
    }
  | {
      type: "separator";
    };

export type FileUserHit = {
  path: string | null;
  accessMode: string | null;
  kind: string;
  deleted: boolean;
};

export type FileUserProcess = {
  pid: number;
  name: string;
  user: string | null;
  executablePath: string | null;
  startToken: string | null;
  hits: FileUserHit[];
  canTerminate: boolean;
  terminateBlockedReason: string | null;
};

export type FileUsersResult = {
  platform: string;
  processes: FileUserProcess[];
  inputPathCount: number;
  checkedPathCount: number;
  truncated: boolean;
  inaccessibleProcessCount: number;
  warnings: string[];
};

export type TerminateFileUserResult = {
  pid: number;
  status: string;
};

export type DialogState =
  | { type: "confirm"; title: string; message: string; confirmLabel?: string; danger?: boolean }
  | {
      type: "prompt";
      title: string;
      initial: string;
      placeholder?: string;
      confirmLabel?: string;
      password?: boolean;
      allowEmpty?: boolean;
    }
  | {
      type: "sftpLogin";
      title: string;
      username: string;
      authMethod: SftpAuthMethod;
      keyPath: string;
      rememberPassword: boolean;
      confirmLabel?: string;
    }
  | { type: "properties"; paths: string[] }
  | { type: "fileUsers"; paths: string[] }
  | { type: "phoneShare"; path: string }
  | { type: "permissions"; paths: string[] }
  | { type: "launchers" }
  | { type: "snapshots" }
  | { type: "network"; editing: NetworkLocation | null }
  | { type: "preview"; path: string; name: string }
  | { type: "compare"; pathA: string; pathB: string }
  | { type: "shortcuts" }
  | { type: "settings" }
  | {
      type: "conflict";
      conflicts: ConflictInfo[];
      sources: string[];
      destDir: string;
      kind: "copy" | "move";
    };

export type ConflictPolicy = "overwrite" | "skip" | "rename";
