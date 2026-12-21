# FileMgrA

以 **Tauri 2 + Rust + Svelte 5 + TypeScript** 開發的跨平台檔案總管（Windows / macOS / Linux），提供簡約美觀的現代介面與類似 Q-Dir 的多窗格工作流。

## 功能特色

- **多窗格與分頁**：支援 1 / 雙欄垂直 / 雙欄水平 / 三欄 / 四欄垂直 / 四宮格版面，每個窗格可獨立開啟多個分頁，版面與路徑自動記住。
- **檔案瀏覽**：麵包屑與可編輯網址列、上一層、前進 / 後退歷史、即時篩選、遞迴搜尋（背景執行、可取消）、顯示隱藏檔案、欄位排序、大型目錄虛擬化捲動。
- **檔案操作**：新增資料夾、重新命名、複製 / 剪下 / 貼上、搬移至回收桶、永久刪除（含確認）、同名衝突處理（重新命名 / 覆蓋 / 跳過 / 全部套用）、背景進度顯示與取消。
- **右鍵選單與啟動器**：目錄右鍵快速開啟終端機、以 VS Code / Cursor / Sublime / JetBrains 等外部程式開啟；自動偵測已安裝工具，並可自訂啟動器指令與路徑變數（`{path}`、`{dir}`、`{name}`）。
- **網路磁碟**：支援 SMB 與 WebDAV 網路位置的儲存、掛載與卸載（macOS `osascript` / `mount_webdav`、Linux `gio` / GVFS、Windows UNC）。
- **快速預覽**：文字檔、圖片（PNG / JPEG / GIF / WebP / BMP）、影片（MP4 / WebM / MOV 等）與文件（PDF / Office）預覽，按 `Space` 快速預覽。
- **屬性檢視**：檔案 / 資料夾大小、時間、權限、連結目標等資訊。
- **檔案監控**：透過 `notify` 監看目前目錄，外部異動時自動刷新。
- **多語系架構**：以 `svelte-i18n` 實作，目前提供繁體中文（`zh-TW`），其餘語系可於 `src/lib/i18n/locales/` 新增字典並註冊。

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
```

## 開發指令

```bash
pnpm install
pnpm tauri dev     # 啟動桌面開發模式
pnpm check         # Svelte / TypeScript 型別檢查
pnpm build         # 僅建置前端
pnpm tauri build   # 打包正式安裝檔（GitHub Releases 用）
```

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

## 發佈

建置完成的安裝檔可發佈至 GitHub Releases。

## Code Signing Policy

Free code signing provided by [SignPath.io](https://signpath.io/), certificate by [SignPath Foundation](https://signpath.org/).

- **Committers & Reviewers**: [@hhz-168](https://github.com/hhz-168)
- **Approvers**: [@hhz-168](https://github.com/hhz-168)
- **Privacy Policy**: FileMgrA is an offline-first local file manager and does not collect or transmit personal data.

## License

This project is licensed under the [MIT License](LICENSE).
