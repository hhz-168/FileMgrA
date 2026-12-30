# FileMgrA

<img src="docs/logo.png" alt="FileMgrA logo" width="128">

**English** | [繁體中文](README.zh-TW.md)

<p>
  <a href="https://github.com/hhz-168/FileMgrA/releases/latest"><img alt="Desktop downloads for Windows, macOS and Linux" height="48" src="https://img.shields.io/badge/Desktop-Windows%20%7C%20macOS%20%7C%20Linux-blue?style=for-the-badge"></a>
</p>

🌐 **Website**: https://hhz-168.github.io/FileMgrA/

A cross-platform file manager (Windows / macOS / Linux) built with **Tauri 2 + Rust + Svelte 5 + TypeScript**, featuring a clean, modern interface and a Q-Dir–style multi-pane workflow.

![FileMgrA](docs/mockup.png)

## Screenshots

| | |
|---|---|
| ![Multi-pane browsing](docs/filemgra-feature-1.png) | ![Quick preview](docs/filemgra-feature-2.png) |
| ![Advanced search](docs/filemgra-feature-3.png) | ![Workspace snapshots](docs/filemgra-feature-4.png) |
| ![Built-in terminal](docs/filemgra-feature-5.png) | |

## Features

- **Multiple panes and tabs**: single / two columns (vertical or horizontal) / three columns / four columns / 2×2 grid layouts. Each pane can hold multiple tabs, and the layout and paths are remembered.
- **Browsing**: breadcrumbs with an editable address bar, go up, back / forward history, instant filtering, hidden files toggle, column sorting, and virtualized scrolling for large folders.
- **Advanced search**: recursive search that runs in the background and can be cancelled. On Windows, NTFS drives are searched through an Everything-style MFT index service (`filemgr-searchd`), and searching from the "This PC" view covers all local drives.
- **File operations**: new folder, rename, copy / cut / paste, move to trash, permanent delete (with confirmation), name-conflict handling (rename / overwrite / skip / apply to all), and background progress with cancellation.
- **Remote-desktop file clipboard**: on Windows, copy/paste works both ways with virtual-file clipboard sources such as RustDesk, AnyDesk, and RDP (FileGroupDescriptorW / FileContents), in addition to standard CF_HDROP paths.
- **Context menu and launchers**: open a terminal or external apps (VS Code / Cursor / Sublime / JetBrains, etc.) from a folder's context menu. Installed tools are detected automatically, and you can define custom launchers with path variables (`{path}`, `{dir}`, `{name}`).
- **Built-in terminal**: VS Code-style bottom panel with shell profiles (PowerShell / cmd / WSL / Git Bash), split panes, in-terminal search, and PuTTY-style Serial COM connections. Right-click copies the selection or pastes when nothing is selected, and dragging files onto the terminal inserts shell-escaped paths without executing them.
- **Who is using this file**: right-click a file or folder to see which processes are holding it (Windows Restart Manager, Linux `/proc`, macOS `lsof`) and end them with confirmation — a File Locksmith-style unlock helper.
- **Share to phone**: right-click a folder to share just that folder over your local network — scan the QR code and the phone browser shows the same file pane (virtualized list included) to browse subfolders, download files, and upload into the current folder. The link carries a random token, only one folder is exposed, and closing the share dialog stops the server immediately.
- **Network locations**: save, mount, and unmount SMB and WebDAV locations (macOS `osascript` / `mount_webdav`, Linux `gio` / GVFS, Windows UNC).
- **Quick preview**: text, images (PNG / JPEG / GIF / WebP / BMP), video (MP4 / WebM / MOV…), audio (MP3 / WAV / FLAC / M4A… with a live spectrum visualizer), and documents (PDF / Office). Press `Space` to preview; video and audio support autoplay and loop options.
- **Properties**: size, timestamps, permissions, link targets, and more for files and folders.
- **File watching**: the current folder is watched with `notify` and refreshes automatically on external changes.
- **Update check**: check for a newer release on GitHub from the Settings dialog.
- **Internationalization**: built on `svelte-i18n`, currently shipping Traditional Chinese (`zh-TW`) and English (`en`). Add more languages under `src/lib/i18n/locales/`.

## Project Structure

```
src/                              Svelte 5 frontend (SvelteKit SPA)
  routes/                         App shell and global shortcuts
  lib/api.ts                      Typed Tauri IPC wrappers
  lib/types.ts                    Domain types
  lib/state/app.svelte.ts         Global state (Svelte 5 runes)
  lib/components/                 UI components and dialogs
  lib/i18n/                       i18n setup and dictionaries
src-tauri/
  src/lib.rs                      Tauri builder, plugins, and command registration
  src/commands/                   System, file, search, launcher, network, preview, and watcher commands
  src/models.rs / error.rs / util.rs / config.rs
  capabilities/default.json       Tauri window permissions
  tauri.conf.json                 Tauri configuration
  tauri.windows.conf.json         Windows-only config (bundles the search service)
searchd/                          Windows NTFS MFT/USN search service (filemgr-searchd)
scripts/prepare-searchd.mjs       Builds filemgr-searchd for bundling (Windows only)
```

## Development

```bash
pnpm install
pnpm tauri dev     # Run the desktop app in development mode
pnpm check         # Svelte / TypeScript type checking
pnpm build         # Build the frontend only
pnpm tauri build   # Build release installers (for GitHub Releases)
```

On Windows, `tauri dev` / `tauri build` automatically build `filemgr-searchd` and bundle it next to the main executable.

## Keyboard Shortcuts

| Shortcut | Action |
| --- | --- |
| `↑` / `↓`, `Home` / `End` | Move selection |
| `Enter` | Open folder / file |
| `Backspace` | Go up one level |
| `Space` | Quick preview |
| `F2` / `F5` | Rename / Refresh |
| `Delete` / `Shift+Delete` | Move to trash / Delete permanently |
| `Cmd/Ctrl + C / X / V` | Copy / Cut / Paste |
| `Cmd/Ctrl + T / W` | New tab / Close tab |
| `Cmd/Ctrl + Tab` | Switch tabs in pane |
| `Cmd/Ctrl + L` | Edit address bar |
| `Cmd/Ctrl + F` | Search current folder |
| `Cmd/Ctrl + A` | Select all |
| `Cmd/Ctrl + Shift + N` | New folder |
| `Cmd/Ctrl + 1–4` | Switch active pane |
| `Cmd/Ctrl + I` | Properties |
| `Alt + ← / → / ↑` | Back / Forward / Up |

## Downloads

Installers for macOS (universal `.dmg`, signed and notarized), Windows (`.exe` / `.msi`), and Linux (`.deb` / `.AppImage`) are available on [GitHub Releases](https://github.com/hhz-168/FileMgrA/releases).

## Code Signing Policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

- **Committers & Reviewers**: [@hhz-168](https://github.com/hhz-168)
- **Approvers**: [@hhz-168](https://github.com/hhz-168)
- **Privacy Policy**: FileMgrA is an offline-first local file manager and does not collect or transmit personal data. The only network request it makes on its own is to the GitHub API when you click "Check for updates" in Settings.

## License

This project is licensed under the [MIT License](LICENSE).

## Code signing policy

Free code signing provided by [SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

- Committers and reviewers: [hhz-168](https://github.com/hhz-168)
- Approvers: [hhz-168](https://github.com/hhz-168)
- Only Windows artifacts built by GitHub Actions from tagged releases of this public repository are submitted for signing; locally built binaries are never signed.
- Privacy: This program will not transfer any information to other networked systems unless specifically requested by the user or the person installing or operating it. FileMgrA only connects to network file services (such as SFTP/FTP servers) that the user configures.

> **Windows note:** Windows installers are not code-signed yet, so SmartScreen may show a warning on first run. Click **More info → Run anyway** to continue. macOS builds are signed and notarized.
