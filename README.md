# FileMgrA

以 **Tauri 2 + Rust + Svelte 5 + TypeScript** 開發的跨平台檔案總管（Windows / macOS / Linux）。

## 目前功能

- 首頁目錄自動載入、可編輯網址列（按 Enter 前往路徑）
- 上一層、重新整理、顯示隱藏檔案切換
- 資料夾優先排序、虛擬欄位：名稱 / 大小 / 修改時間
- 雙擊資料夾進入、雙擊檔案以系統預設程式開啟
- 鍵盤操作：`↑` / `↓` 移動選取、`Enter` 開啟、`Backspace` 回上一層
- 符號連結與失效連結安全處理

## 目錄結構

```
src/                       Svelte 5 前端（SvelteKit SPA）
  routes/+page.svelte      主要檔案列表 UI
src-tauri/
  src/lib.rs               Rust 指令：home_dir、list_dir
  capabilities/default.json Tauri 權限設定
  tauri.conf.json          Tauri 設定
```

## 開發指令

```bash
pnpm install
pnpm tauri dev     # 啟動桌面開發模式
pnpm check         # Svelte / TypeScript 型別檢查
pnpm build         # 僅建置前端
pnpm tauri build   # 打包正式安裝檔
```

## 下一步建議

- 分頁 / 雙欄 / 麵包屑路徑
- 檔案操作：複製、搬移、刪除（`trash` crate 丟回收桶）、新增資料夾、重新命名
- 檔案監控（`notify`）自動刷新、搜尋（`walkdir` / `ignore`）
- 縮圖與系統圖示、拖放、右鍵選單
- 虛擬滾動處理大量檔案（`@tanstack/svelte-virtual`）
