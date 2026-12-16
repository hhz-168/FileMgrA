import { invoke } from "@tauri-apps/api/core";
import type {
  AppError,
  ClipboardFiles,
  ListFields,
  CompareResult,
  ConflictInfo,
  DirListing,
  DirStats,
  DiskSpace,
  DriveInfo,
  FileInfo,
  Launcher,
  LauncherInput,
  NetworkLocation,
  NetworkLocationInput,
  OpResult,
  PreviewData,
  SearchOptions,
  SystemDirs,
} from "./types";

export const api = {
  homeDir: () => invoke<string>("home_dir"),
  getSystemDirs: () => invoke<SystemDirs>("get_system_dirs"),
  listDrives: () => invoke<DriveInfo[]>("list_drives"),
  diskSpace: (path: string) => invoke<DiskSpace>("disk_space", { path }),
  getFileInfo: (path: string) => invoke<FileInfo>("get_file_info", { path }),
  dirStats: (path: string) => invoke<DirStats>("dir_stats", { path }),

  listDir: (path: string, fields: ListFields = { size: true, modified: true }) =>
    invoke<DirListing>("list_dir", { path, fields }),
  mkdir: (parent: string, name: string) => invoke<string>("mkdir", { parent, name }),
  rename: (path: string, newName: string) => invoke<string>("rename", { path, newName }),
  deleteToTrash: (paths: string[]) => invoke<OpResult>("delete_to_trash", { paths }),
  deletePermanent: (paths: string[]) => invoke<OpResult>("delete_permanent", { paths }),
  checkConflicts: (sources: string[], destDir: string) =>
    invoke<ConflictInfo[]>("check_conflicts", { sources, destDir }),
  copyFiles: (opId: string, sources: string[], destDir: string, policy: string) =>
    invoke<OpResult>("copy_files", { opId, sources, destDir, policy }),
  moveFiles: (opId: string, sources: string[], destDir: string, policy: string) =>
    invoke<OpResult>("move_files", { opId, sources, destDir, policy }),
  cancelOperation: (opId: string) => invoke<void>("cancel_operation", { opId }),

  searchFiles: (searchId: string, root: string, query: string, options: SearchOptions) =>
    invoke<void>("search_files", { searchId, root, query, options }),
  cancelSearch: (searchId: string) => invoke<void>("cancel_search", { searchId }),

  listLaunchers: () => invoke<Launcher[]>("list_launchers"),
  saveLauncher: (launcher: LauncherInput) => invoke<Launcher>("save_launcher", { launcher }),
  deleteLauncher: (id: string) => invoke<void>("delete_launcher", { id }),
  openWithLauncher: (launcherId: string, paths: string[]) =>
    invoke<void>("open_with_launcher", { launcherId, paths }),
  openInTerminal: (dir: string) => invoke<void>("open_in_terminal", { dir }),
  openDefault: (path: string) => invoke<void>("open_default", { path }),
  revealInFileManager: (path: string) => invoke<void>("reveal_in_file_manager", { path }),
  writeFileClipboard: (paths: string[], cut: boolean) =>
    invoke<void>("write_file_clipboard", { paths, cut }),
  readFileClipboard: () => invoke<ClipboardFiles | null>("read_file_clipboard"),
  clearFileClipboard: () => invoke<void>("clear_file_clipboard"),

  listNetworkLocations: () => invoke<NetworkLocation[]>("list_network_locations"),
  saveNetworkLocation: (input: NetworkLocationInput) =>
    invoke<NetworkLocation>("save_network_location", { input }),
  deleteNetworkLocation: (id: string) => invoke<void>("delete_network_location", { id }),
  mountNetworkLocation: (location: NetworkLocation) =>
    invoke<string>("mount_network_location", { location }),
  unmountNetworkLocation: (location: NetworkLocation, mountPath: string) =>
    invoke<void>("unmount_network_location", { location, mountPath }),

  compareFiles: (pathA: string, pathB: string) =>
    invoke<CompareResult>("compare_files", { pathA, pathB }),

  readPreview: (path: string, maxSide?: number) =>
    invoke<PreviewData>("read_preview", { path, maxSide }),
  getThumbnail: (path: string, size?: number) =>
    invoke<string | null>("get_thumbnail", { path, size }),

  watchDir: (path: string) => invoke<void>("watch_dir", { path }),
  unwatchDir: (path: string) => invoke<void>("unwatch_dir", { path }),

  loadSettings: () => invoke<Record<string, unknown>>("load_settings"),
  saveSettings: (settings: Record<string, unknown>) =>
    invoke<void>("save_settings", { settings }),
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
