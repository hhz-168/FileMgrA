# FileMgrA

<img src="docs/logo.png" alt="FileMgrA logo" width="128">

[English](README.md) | **繁體中文**

<p>
  <a href="https://github.com/hhz-168/FileMgrA/releases/latest"><img alt="桌面版下載（Windows、macOS、Linux）" height="48" src="https://img.shields.io/badge/Desktop-Windows%20%7C%20macOS%20%7C%20Linux-blue?style=for-the-badge"></a>
</p>

🌐 **介紹網站**：https://hhz-168.github.io/FileMgrA/

以 **Tauri 2 + Rust + Svelte 5 + TypeScript** 開發的跨平台檔案總管（Windows / macOS / Linux），提供簡約美觀的現代介面與類似 Q-Dir 的多窗格工作流。

![FileMgrA](docs/mockup.zh-TW.png)

## 畫面截圖

| | |
|---|---|
| ![多窗格瀏覽](docs/filemgra-feature-1.zh-TW.png) | ![快速預覽](docs/filemgra-feature-2.zh-TW.png) |
| ![進階搜尋](docs/filemgra-feature-3.zh-TW.png) | ![工作區快照](docs/filemgra-feature-4.zh-TW.png) |
| ![內建終端機](docs/filemgra-feature-5.zh-TW.png) | |

## 功能特色

- **多窗格與分頁**：支援 1 / 雙欄垂直 / 雙欄水平 / 三欄 / 四欄垂直 / 四宮格版面，每個窗格可獨立開啟多個分頁，版面與路徑自動記住。
- **檔案瀏覽**：麵包屑與可編輯網址列、上一層、前進 / 後退歷史、即時篩選、顯示隱藏檔案、欄位排序、大型目錄虛擬化捲動。
- **進階搜尋**：遞迴搜尋（背景執行、可取消）。Windows 上的 NTFS 磁碟透過類似 Everything 的 MFT 索引服務（`filemgr-searchd`）搜尋，在「電腦」檢視下搜尋會涵蓋所有本機磁碟。
- **檔案操作**：新增資料夾、重新命名、複製 / 剪下 / 貼上、搬移至回收桶、永久刪除（含確認）、同名衝突處理（重新命名 / 覆蓋 / 跳過 / 全部套用）、背景進度顯示與取消。
- **遠端桌面檔案剪貼簿**：Windows 上除標準 CF_HDROP 路徑外，也支援 RustDesk、AnyDesk、RDP 等虛擬檔案剪貼簿（FileGroupDescriptorW／FileContents）雙向複製貼上。
- **右鍵選單與啟動器**：目錄右鍵快速開啟終端機、以 VS Code / Cursor / Sublime / JetBrains 等外部程式開啟；自動偵測已安裝工具，並可自訂啟動器指令與路徑變數（`{path}`、`{dir}`、`{name}`）。
- **內建終端機**：VS Code 式底部面板，支援 shell profiles（PowerShell／cmd／WSL／Git Bash）、分割窗格、終端機內搜尋與 PuTTY 式 Serial COM 連線。右鍵有選取時複製、沒選取時貼上；把檔案拖到終端機上會插入依 shell 跳脫的路徑，不會自動執行。
- **解除鎖定（誰正在使用）**：檔案或資料夾右鍵可查看哪些程序正在占用（Windows Restart Manager、Linux `/proc`、macOS `lsof`），並可在二次確認後結束該程序，類似 PowerToys File Locksmith。
- **分享給手機**：目錄右鍵即可只分享該目錄到區網——手機掃 QR Code 後，瀏覽器會顯示同一個檔案窗（含虛擬列表），可瀏覽子目錄、下載檔案、上傳到目前目錄。連結帶隨機 token、只暴露單一目錄，關閉分享視窗即立即停止 server。
- **網路磁碟**：支援 SMB 與 WebDAV 網路位置的儲存、掛載與卸載（macOS `osascript` / `mount_webdav`、Linux `gio` / GVFS、Windows UNC）。
- **快速預覽**：文字檔、圖片（PNG / JPEG / GIF / WebP / BMP）、影片（MP4 / WebM / MOV 等）、音樂（MP3 / WAV / FLAC / M4A 等，含即時音波）與文件（PDF / Office），按 `Space` 快速預覽；影片與音樂可設定自動播放與循環播放。
- **屬性檢視**：檔案 / 資料夾大小、時間、權限、連結目標等資訊。
- **檔案監控**：透過 `notify` 監看目前目錄，外部異動時自動刷新。
- **檢查更新**：可在設定頁檢查 GitHub 上是否有新版本。
- **多語系架構**：以 `svelte-i18n` 實作，目前提供繁體中文（`zh-TW`）與英文（`en`），其餘語系可於 `src/lib/i18n/locales/` 新增字典並註冊。

## 目錄結構

```
src/                              Svelte 5 前端（SvelteKit SPA）
  routes/                         應用程式外殼與全域快捷鍵
  lib/api.ts                      Tauri IPC 型別封裝
  lib/types.ts                    領域型別定義
  lib/state/app.svelte.ts         全域狀態（Svelte 5 Runes）
  lib/components/                 所有 UI 元件與對話框
  lib/i18n/                       多語系設定與字典
src-tauri/
  src/lib.rs                      Tauri Builder、外掛與指令註冊
  src/commands/                   系統、檔案、搜尋、啟動器、網路、預覽、監控指令
  src/models.rs / error.rs / util.rs / config.rs
  capabilities/default.json       Tauri 視窗權限設定
  tauri.conf.json                 Tauri 設定
  tauri.windows.conf.json         Windows 專用設定（打包搜尋服務）
searchd/                          Windows NTFS MFT/USN 搜尋服務（filemgr-searchd）
scripts/prepare-searchd.mjs       編譯 filemgr-searchd 供打包使用（僅 Windows）
```

## 開發指令

```bash
pnpm install
pnpm tauri dev     # 啟動桌面開發模式
pnpm check         # Svelte / TypeScript 型別檢查
pnpm build         # 僅建置前端
pnpm tauri build   # 打包正式安裝檔（GitHub Releases 用）
```

在 Windows 上，`tauri dev` / `tauri build` 會自動編譯 `filemgr-searchd` 並打包到主程式旁邊。

## 主要快捷鍵

| 快捷鍵 | 功能 |
| --- | --- |
| `↑` / `↓`、`Home` / `End` | 移動選取 |
| `Enter` | 開啟目錄 / 檔案 |
| `Backspace` | 回到上一層 |
| `Space` | 快速預覽 |
| `F2` / `F5` | 重新命名 / 重新整理 |
| `Delete` / `Shift+Delete` | 移至回收桶 / 永久刪除 |
| `Cmd/Ctrl + C / X / V` | 複製 / 剪下 / 貼上 |
| `Cmd/Ctrl + T / W` | 新增分頁 / 關閉分頁 |
| `Cmd/Ctrl + Tab` | 切換窗格分頁 |
| `Cmd/Ctrl + L` | 編輯網址列 |
| `Cmd/Ctrl + F` | 搜尋目前目錄 |
| `Cmd/Ctrl + A` | 全選 |
| `Cmd/Ctrl + Shift + N` | 新增資料夾 |
| `Cmd/Ctrl + 1–4` | 切換作用中窗格 |
| `Cmd/Ctrl + I` | 屬性 |
| `Alt + ← / → / ↑` | 上一頁 / 下一頁 / 上一層 |

## 下載

macOS（universal `.dmg`，已簽章與公證）、Windows（`.exe` / `.msi`）與 Linux（`.deb` / `.AppImage`）安裝檔請至 [GitHub Releases](https://github.com/hhz-168/FileMgrA/releases) 下載。

## 程式碼簽章政策

Windows 程式碼簽章由 [SignPath.io](https://signpath.io/) 免費提供，憑證由 [SignPath Foundation](https://signpath.org/) 核發。

- **提交者與審查者**：[@hhz-168](https://github.com/hhz-168)
- **核准者**：[@hhz-168](https://github.com/hhz-168)
- **隱私權政策**：FileMgrA 是以離線使用為主的本機檔案總管，不會蒐集或傳送任何個人資料。程式唯一會主動發出的網路請求，是在設定頁按下「檢查更新」時連線至 GitHub API。

## 授權

本專案採用 [MIT 授權](LICENSE)。
