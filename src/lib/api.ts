import { Channel, invoke } from "@tauri-apps/api/core";
import { phoneFetchJson as phoneFetchJsonWithBase } from "./phoneFetch";

// 分享給手機：手機瀏覽器以 /s/{token}/phone 開啟同一套前端，
// api 改走 HTTP transport；桌面版維持 Tauri invoke。
const phoneMatch =
  typeof window !== "undefined"
    ? /^\/s\/([0-9a-fA-F]+)\/phone\/?$/.exec(window.location.pathname)
    : null;
export const isPhoneMode = phoneMatch !== null;
const phoneApiBase = phoneMatch ? `/s/${phoneMatch[1]}/api` : "";

export interface PhoneShareAddress {
  ip: string;
  interfaceName: string;
  isDefault: boolean;
  isVpnLike: boolean;
}
export interface PhoneShareInfo {
  rootPath: string;
  rootName: string;
  port: number;
  token: string;
  addresses: PhoneShareAddress[];
  defaultIp: string | null;
  qrSvg: string | null;
}
export interface PhoneShareStatus {
  active: boolean;
  rootName: string | null;
  port: number | null;
  requests: number;
  downloads: number;
  uploads: number;
  lastAccessMs: number | null;
}
export interface PhoneSession {
  rootName: string;
  locale: string;
}

async function phoneFetchJson<T>(path: string): Promise<T> {
  return phoneFetchJsonWithBase<T>(phoneApiBase, path);
}


// 拖曳出視窗時顯示的游標預覽圖示（app icon 32x32，PNG data URL）
const DRAG_ICON = "data:image/png;base64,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";
import { DirListingData } from "./types";
import type {
  AppError,
  ClipboardFiles,
  ClipboardInspection,
  ClipboardWriteResult,
  ListFields,
  CompareResult,
  ConflictInfo,
  DirListing,
  DirStats,
  DiskSpace,
  DriveInfo,
  FileInfo,
  FileUsersResult,
  Launcher,
  LauncherInput,
  NetworkLocation,
  NetworkLocationInput,
  OpResult,
  PreviewData,
  PropertiesInfo,
  PropertiesStats,
  SearchOptions,
  SystemDirs,
  TerminateFileUserResult,
} from "./types";

export interface SerialPortInfo {
  name: string;
  description: string;
}

export interface ShellProfile {
  id: string;
  label: string;
  canElevate: boolean;
}

export interface SerialOptions {
  port: string;
  baudRate: number;
  dataBits: number;
  parity: string;
  stopBits: number;
  flowControl: string;
}

export const api = {
  homeDir: () => invoke<string>("home_dir"),
  getSystemDirs: () => invoke<SystemDirs>("get_system_dirs"),
  listDrives: () => invoke<DriveInfo[]>("list_drives"),
  diskSpace: (path: string) => invoke<DiskSpace>("disk_space", { path }),
  getFileInfo: (path: string) => invoke<FileInfo>("get_file_info", { path }),
  dirStats: (path: string) => invoke<DirStats>("dir_stats", { path }),
  propertiesInfo: (opId: string, paths: string[]) =>
    invoke<PropertiesInfo>("properties_info", { opId, paths }),
  beginPropertiesStats: (opId: string) =>
    invoke<void>("begin_properties_stats", { opId }),
  endPropertiesStats: (opId: string) =>
    invoke<void>("end_properties_stats", { opId }),
  propertiesStats: (opId: string, paths: string[]) =>
    invoke<PropertiesStats>("properties_stats", { opId, paths }),

  listDir: async (
    path: string,
    fields: ListFields = { size: true, modified: true }
  ): Promise<DirListing> => {
    // 後端精簡格式：[name, flags, size, modified]，path/extension 在此重組
    type Compact = {
      path: string;
      parent: string | null;
      entries: [string, number, number, number | null][];
      truncated: boolean;
    };
    const raw = isPhoneMode
      ? await phoneFetchJson<Compact>(`/list?path=${encodeURIComponent(path)}`)
      : await invoke<Compact>("list_dir", { path, fields });
    const sep =
      !isPhoneMode && raw.path.includes("\\") && !raw.path.startsWith("sftp://")
        ? "\\"
        : "/";
    const base = raw.path === "" ? "" : raw.path.endsWith(sep) ? raw.path : raw.path + sep;
    return new DirListingData({
      path: raw.path,
      parent: raw.parent,
      truncated: raw.truncated,
      entries: raw.entries.map(([name, flags, size, modified]) => {
        const isDir = (flags & 1) !== 0;
        const dot = name.lastIndexOf(".");
        return {
          name,
          path: base + name,
          isDir,
          isSymlink: (flags & 2) !== 0,
          isHidden: (flags & 4) !== 0,
          size,
          modified,
          extension:
            !isDir && dot > 0 ? name.slice(dot + 1).toLowerCase() : null,
        };
      }),
    });
  },
  perfLog: (msg: string) => invoke<void>("perf_log", { msg }).catch(() => {}),
  mkdir: (parent: string, name: string) => invoke<string>("mkdir", { parent, name }),
  createFile: (parent: string, name: string) =>
    invoke<string>("create_file", { parent, name }),
  rename: (path: string, newName: string) => invoke<string>("rename", { path, newName }),
  deleteToTrash: (paths: string[]) => invoke<OpResult>("delete_to_trash", { paths }),
  deletePermanent: (paths: string[]) => invoke<OpResult>("delete_permanent", { paths }),
  setFilePermissions: (paths: string[], mode: number) =>
    invoke<OpResult>("set_file_permissions", { paths, mode }),
  findFileUsers: (paths: string[]) =>
    invoke<FileUsersResult>("find_file_users", { paths }),
  terminateFileUser: (
    pid: number,
    paths: string[],
    expectedName: string | null,
    expectedExecutablePath: string | null,
    expectedStartToken: string | null
  ) =>
    invoke<TerminateFileUserResult>("terminate_file_user", {
      pid,
      paths,
      expectedName,
      expectedExecutablePath,
      expectedStartToken,
    }),
  checkConflicts: (sources: string[], destDir: string) =>
    invoke<ConflictInfo[]>("check_conflicts", { sources, destDir }),
  copyFiles: (opId: string, sources: string[], destDir: string, policy: string) =>
    invoke<OpResult>("copy_files", { opId, sources, destDir, policy }),
  moveFiles: (opId: string, sources: string[], destDir: string, policy: string) =>
    invoke<OpResult>("move_files", { opId, sources, destDir, policy }),
  defaultTransferKind: (sources: string[], destDir: string) =>
    invoke<"copy" | "move">("default_transfer_kind", { sources, destDir }),
  cancelOperation: (opId: string) => invoke<void>("cancel_operation", { opId }),

  searchFiles: (searchId: string, root: string, query: string, options: SearchOptions) =>
    invoke<void>("search_files", { searchId, root, query, options }),
  cancelSearch: (searchId: string) => invoke<void>("cancel_search", { searchId }),

  listLaunchers: () => invoke<Launcher[]>("list_launchers"),
  saveLauncher: (launcher: LauncherInput) => invoke<Launcher>("save_launcher", { launcher }),
  deleteLauncher: (id: string) => invoke<void>("delete_launcher", { id }),
  openWithLauncher: (launcherId: string, paths: string[]) =>
    invoke<void>("open_with_launcher", { launcherId, paths }),
  openDefault: (path: string) => invoke<void>("open_default", { path }),
  printFile: (path: string) => invoke<void>("print_file", { path }),
  revealInFileManager: (path: string) => invoke<void>("reveal_in_file_manager", { path }),
  writeFileClipboard: (paths: string[], cut: boolean) =>
    invoke<ClipboardWriteResult>("write_file_clipboard", { paths, cut }),
  readFileClipboard: () => invoke<ClipboardFiles | null>("read_file_clipboard"),
  inspectFileClipboard: (destDir: string | null) =>
    invoke<ClipboardInspection>("inspect_file_clipboard", { destDir }),
  pasteVirtualClipboard: (
    opId: string,
    destDir: string,
    policy: string,
    sequence: number | null
  ) =>
    invoke<OpResult>("paste_virtual_clipboard", { opId, destDir, policy, sequence }),
  showWindowsShellMenu: (paths: string[], x: number, y: number) =>
    invoke<void>("show_windows_shell_menu", { paths, x, y }),
  startDrag: async (paths: string[]) => {
    const onEvent = new Channel<unknown>();
    await invoke("plugin:drag|start_drag", {
      item: paths,
      image: DRAG_ICON,
      options: { mode: "copy" },
      onEvent,
    });
  },

  listNetworkLocations: () => invoke<NetworkLocation[]>("list_network_locations"),
  saveNetworkLocation: (input: NetworkLocationInput) =>
    invoke<NetworkLocation>("save_network_location", { input }),
  deleteNetworkLocation: (id: string) => invoke<void>("delete_network_location", { id }),
  mountNetworkLocation: (location: NetworkLocation, password?: string | null) =>
    invoke<string>("mount_network_location", { location, password: password ?? null }),
  unmountNetworkLocation: (location: NetworkLocation, mountPath: string) =>
    invoke<void>("unmount_network_location", { location, mountPath }),
  sftpSavePassword: (authority: string, password: string) =>
    invoke<void>("sftp_save_password", { authority, password }),
  sftpLoadPassword: (authority: string) =>
    invoke<string | null>("sftp_load_password", { authority }),
  sftpDeletePassword: (authority: string) =>
    invoke<void>("sftp_delete_password", { authority }),

  compareFiles: (pathA: string, pathB: string) =>
    invoke<CompareResult>("compare_files", { pathA, pathB }),

  readPreview: (path: string, maxSide?: number) =>
    invoke<PreviewData>("read_preview", { path, maxSide }),
  readFileRange: (path: string, offset: number, length: number) =>
    invoke<ArrayBuffer>("read_file_range", { path, offset, length }),
  getThumbnail: async (path: string, size?: number): Promise<string | null> => {
    if (!isPhoneMode) return invoke<string | null>("get_thumbnail", { path, size });
    try {
      const res = await fetch(
        `${phoneApiBase}/thumbnail?path=${encodeURIComponent(path)}&size=${size ?? 96}`,
        { signal: AbortSignal.timeout(10000) }
      );
      if (!res.ok) return null;
      const blob = await res.blob();
      return await new Promise<string | null>((resolve) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result));
        reader.onerror = () => resolve(null);
        reader.readAsDataURL(blob);
      });
    } catch {
      return null;
    }
  },

  watchDir: (path: string) => invoke<void>("watch_dir", { path }),
  unwatchDir: (path: string) => invoke<void>("unwatch_dir", { path }),

  terminalListShellProfiles: () => invoke<ShellProfile[]>("terminal_list_shell_profiles"),
  terminalSpawnShell: (
    id: string,
    profileId: string | null,
    cwd: string | null,
    cols: number,
    rows: number
  ) => invoke<string>("terminal_spawn_shell", { id, profileId, cwd, cols, rows }),
  terminalOpenElevated: (profileId: string, cwd: string | null) =>
    invoke<void>("terminal_open_elevated", { profileId, cwd }),
  terminalListSerialPorts: () => invoke<SerialPortInfo[]>("terminal_list_serial_ports"),
  terminalSpawnSerial: (id: string, options: SerialOptions) =>
    invoke<void>("terminal_spawn_serial", { id, ...options }),
  terminalSerialSetLog: (id: string, path: string | null, timestamps: boolean) =>
    invoke<void>("terminal_serial_set_log", { id, path, timestamps }),
  terminalSerialSetControl: (id: string, dtr: boolean | null, rts: boolean | null) =>
    invoke<void>("terminal_serial_set_control", { id, dtr, rts }),
  terminalSerialSendFile: (id: string, path: string) =>
    invoke<void>("terminal_serial_send_file", { id, path }),
  terminalSerialCancelSend: (id: string) =>
    invoke<void>("terminal_serial_cancel_send", { id }),
  terminalWrite: (id: string, data: string) => invoke<void>("terminal_write", { id, data }),
  terminalResize: (id: string, cols: number, rows: number) =>
    invoke<void>("terminal_resize", { id, cols, rows }),
  terminalKill: (id: string) => invoke<void>("terminal_kill", { id }),

  startPhoneShare: (path: string, locale: string) =>
    invoke<PhoneShareInfo>("start_phone_share", { path, locale }),
  stopPhoneShare: () => invoke<void>("stop_phone_share"),
  phoneShareStatus: () => invoke<PhoneShareStatus>("phone_share_status"),
  phoneShareQr: (ip: string) => invoke<string | null>("phone_share_qr", { ip }),
  phoneSession: () => phoneFetchJson<PhoneSession>("/session"),
  phoneDownloadUrl: (path: string) =>
    `${phoneApiBase}/download?path=${encodeURIComponent(path)}`,
  phoneUpload: (
    dir: string,
    file: File,
    onProgress?: (loaded: number, total: number) => void
  ): Promise<{ name: string; size: number }> =>
    new Promise((resolve, reject) => {
      const xhr = new XMLHttpRequest();
      xhr.open(
        "POST",
        `${phoneApiBase}/upload?dir=${encodeURIComponent(dir)}&name=${encodeURIComponent(file.name)}`
      );
      xhr.upload.onprogress = (event) => {
        if (event.lengthComputable) onProgress?.(event.loaded, event.total);
      };
      xhr.onload = () => {
        try {
          const data = JSON.parse(xhr.responseText) as {
            name?: string;
            size?: number;
            code?: string;
            message?: string;
          };
          if (xhr.status >= 200 && xhr.status < 300 && data.name) {
            resolve({ name: data.name, size: data.size ?? file.size });
          } else {
            reject({
              code: data.code ?? "PHONE_SHARE_UPLOAD",
              message: data.message ?? `HTTP ${xhr.status}`,
            });
          }
        } catch {
          reject({ code: "PHONE_SHARE_UPLOAD", message: `HTTP ${xhr.status}` });
        }
      };
      xhr.onerror = () =>
        reject({ code: "PHONE_SHARE_UPLOAD", message: "network error" });
      xhr.onabort = () =>
        reject({ code: "PHONE_SHARE_UPLOAD", message: "upload aborted" });
      xhr.send(file);
    }),

  loadSettings: () => invoke<Record<string, unknown>>("load_settings"),
  saveSettings: (settings: Record<string, unknown>) =>
    invoke<void>("save_settings", { settings }),
  loadDemoScene: () =>
    invoke<{ terminalCommand?: string } | null>("load_demo_scene"),
};

export function toAppError(err: unknown): AppError {
  if (err && typeof err === "object" && "code" in err && "message" in err) {
    const e = err as AppError;
    return { code: String(e.code), message: String(e.message), params: e.params };
  }
  if (typeof err === "string") {
    return { code: "UNKNOWN", message: err };
  }
  if (err instanceof Error) {
    return { code: "UNKNOWN", message: err.message };
  }
  return { code: "UNKNOWN", message: String(err) };
}
