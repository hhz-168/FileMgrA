# FileMgrA 開發計劃書

> 跨平台檔案總管（Windows / macOS / Linux）
> 技術棧：Tauri 2 + Rust + Svelte 5 + TypeScript + Vite（SvelteKit SPA）

---

## 1. 專案目標

打造一個**輕量、快速、原生整合良好**的跨平台桌面檔案總管：

- 安裝檔小（目標 5–15 MB）、記憶體佔用低、啟動快
- 檔案 I/O 由 Rust 後端負責，前端只做呈現與互動
- 支援 Windows、macOS、Linux 三個桌面平台
- 核心體驗對標 Finder / Windows 檔案總管 / Nautilus 的常用功能
- **美觀簡約的網頁式 UI/UX**（現代、乾淨、一致的跨平台視覺，不模仿特定原生外觀）
- **Q-Dir 風格版面**：可切換單／雙／三／四欄（垂直／水平分割），每欄各自擁有分頁、獨立路徑與歷史
- **像 Windows 一樣便利的右鍵選單**：在 macOS 等平台也能對目錄右鍵「在 VS Code 中開啟」、在終端機開啟、以其他程式開啟等
- **多語系架構**：先實作繁體中文（zh-TW），功能穩定後再補其他語系字典
- **支援網路位置**：SMB、WebDAV 網路磁碟（透過作業系統掛載或原生 UNC）

### 非目標（初版不做）

- 雲端同步、檔案比對、壓縮檔管理、內建預覽編輯器
- 行動端（Android / iOS）支援

---

## 2. 技術棧與專案結構

| 層 | 技術 | 說明 |
|---|---|---|
| 桌面殼層 | Tauri 2 | 視窗、權限、打包、IPC |
| 後端 | Rust（edition 2024） | 檔案系統操作、監控、搜尋、縮圖 |
| 前端 | Svelte 5 + TypeScript | Runes 響應式、UI 互動 |
| 建置 | Vite 8 + SvelteKit（adapter-static SPA） | 前端建置 |
| 多語系 | `svelte-i18n` + JSON 字典 | 先 `zh-TW`，預留其他語系；UI 字串全數走 key |
| 套件管理 | pnpm | 前端依賴 |

### 目前專案結構

```
FileMgrA/
├─ src/
│  └─ routes/+page.svelte          # 目前唯一頁面（檔案列表）
├─ src-tauri/
│  ├─ src/lib.rs                   # Tauri 指令：home_dir、list_dir
│  ├─ src/main.rs                  # 入口
│  ├─ capabilities/default.json    # 權限設定
│  └─ tauri.conf.json              # 視窗與打包設定
├─ PLAN.md                         # 本計劃書
└─ README.md
```

### 目標架構（重構後）

```
src/
├─ lib/
│  ├─ api/          # invoke 封裝（型別安全）
│  ├─ i18n/         # svelte-i18n 設定與 locales/zh-TW.json（預留 en、zh-CN…）
│  ├─ components/   # Toolbar、Sidebar、PaneGrid、PaneTabs、FileList、Breadcrumb、
│  │                # ContextMenu、Dialog、Toast、ProgressBar、StatusBar
│  ├─ stores/       # 版面窗格、各窗格分頁與路徑、選取、排序、設定、操作佇列
│  └─ utils/        # 格式化、排序、路徑處理
└─ routes/+page.svelte

src-tauri/src/
├─ lib.rs           # Builder、plugin、指令註冊、事件發送
├─ commands/
│  ├─ fs.rs         # list_dir、copy、move、delete、rename、mkdir
│  ├─ search.rs     # 搜尋
│  ├─ launchers.rs  # 啟動器偵測與外部程式啟動
│  └─ network.rs    # SMB/WebDAV 網路位置管理與掛載
├─ models.rs        # DirEntryInfo、DirListing、錯誤碼、操作進度事件
├─ watcher.rs       # notify 目錄監控
├─ thumbnail.rs     # 縮圖產生
└─ platform/        # 平台差異（隱藏檔、回收桶、系統圖示、磁碟清單、掛載指令）
```

---

## 3. 功能清單與優先級

優先級：**P0** 必要（MVP）／**P1** 重要／**P2** 加分

### 3.1 導航（Navigation）

| # | 功能 | 優先級 | 備註 |
|---|---|---|---|
| N1 | 路徑列（可輸入按 Enter 前往） | P0 | 已有雛形 |
| N2 | 上一層 / 首頁 / 重新整理 | P0 | 已有雛形 |
| N3 | 麵包屑路徑（可點擊各層） | P0 | 取代純輸入框，或雙模式 |
| N4 | 側邊欄（家目錄、桌面、文件、下載、磁碟） | P0 | Windows 磁碟機代號 A:–Z: |
| N5 | 前進 / 後退歷史（Alt+← / Alt+→、滑鼠側鍵） | P0 | |
| N6 | 分頁（Ctrl/Cmd+T / W / Tab），每欄各自擁有分頁列 | P0 | 每個窗格可有自己的分頁；每分頁獨立歷史與路徑 |
| N7 | Q-Dir 風格多欄版面：可選 1／2／3／4 欄、垂直或水平分割、欄寬可拖拉調整 | P0 | 每欄獨立路徑、排序、歷史、選取狀態 |
| N8 | 跨欄操作：欄與欄之間拖放、透過右鍵／快捷鍵複製移動 | P1 | 方便在兩欄間搬移檔案 |
| N9 | 版面預設集：儲存常用的欄位排列（如 2 欄左右、4 欄田字） | P2 | 設定持久化 |

### 3.2 檔案列表與顯示（View）

| # | 功能 | 優先級 | 備註 |
|---|---|---|---|
| V1 | 詳細清單（名稱 / 大小 / 類型 / 修改時間） | P0 | 已有名稱/大小/日期 |
| V2 | 欄位排序（點欄位標題、升降切換） | P0 | 目前只依資料夾優先＋名稱 |
| V3 | 虛擬滾動（大量檔案不卡） | P0 | `@tanstack/svelte-virtual` 或自寫 |
| V4 | 圖示檢視（大圖示、格狀） | P1 | 需縮圖／系統圖示 |
| V5 | 隱藏檔切換 | P0 | 已有 |
| V6 | 顯示副檔名／類型欄位 | P1 | 依 extension 對應類型名稱 |
| V7 | 狀態列（選取數量、總大小、磁碟剩餘空間） | P1 | 磁碟空間需 Rust sysinfo |
| V8 | 視圖／排序設定持久化 | P1 | tauri-plugin-store |

### 3.3 選取與互動（Interaction）

| # | 功能 | 優先級 | 備註 |
|---|---|---|---|
| I1 | 單擊選取、雙擊開啟 | P0 | 已有雛形 |
| I2 | 多選（Ctrl/Cmd+點擊、Shift+範圍、Ctrl+A） | P0 | |
| I3 | 鍵盤導航（↑↓←→、Home/End、Enter、Backspace、Space 預覽） | P0 | 部分已有 |
| I4 | 右鍵選單（依選取項目 / 空白處不同） | P0 | |
| I5 | 拖放（OS 檔案拖入、內部搬移、拖到分頁/側邊欄） | P1 | Tauri drag-drop 事件 |
| I6 | 拖出到其他應用程式 | P2 | 平台相關 |
| I7 | 檔名行內重新命名（F2 / 慢速再點擊） | P1 | |
| I8 | 快速定位（直接輸入字元跳轉） | P2 | 像 Windows 檔案總管 |

### 3.4 檔案操作（Operations）

| # | 功能 | 優先級 | 備註 |
|---|---|---|---|
| O1 | 新增資料夾 | P0 | |
| O2 | 重新命名（含防呆：路徑分隔字元、保留名稱） | P0 | |
| O3 | 刪除到回收桶 | P0 | `trash` crate；確認對話框 |
| O4 | 永久刪除（Shift+Delete） | P1 | 二次確認 |
| O5 | 複製 / 貼上（Ctrl+C / Ctrl+V） | P0 | 同目錄貼上自動「複本」命名 |
| O6 | 剪下 / 移動 | P0 | 同磁碟 `rename`，跨磁碟 copy+delete |
| O7 | 衝突處理（略過 / 覆蓋 / 改名 / 全部套用） | P0 | 對話框 |
| O8 | 操作佇列與進度（複製/移動/刪除進度、取消） | P0 | Rust 分批 + 事件回報進度 |
| O9 | 復原（Ctrl+Z） | P2 | 先做同名/rename 的簡單 stack |
| O10 | 開啟方式（以其他程式開啟、在系統檔案總管顯示、在終端機開啟） | P1 | opener plugin；詳見 3.8 |

### 3.5 搜尋與檔案資訊（Search & Info）

| # | 功能 | 優先級 | 備註 |
|---|---|---|---|
| S1 | 目前目錄即時篩選（輸入關鍵字） | P0 | 前端過濾即可 |
| S2 | 遞迴搜尋（名稱 / glob / 可選內容） | P1 | `walkdir` / `ignore` crate，可取消 |
| S3 | 檔案屬性對話框（路徑、大小、權限、時間） | P1 | |
| S4 | 縮圖（圖片、影片首格 → 後期） | P1 | `image` + `rayon`，平行 + 快取 |
| S5 | 系統圖示（依副檔名/檔案類型） | P1 | `file_icon_provider` 或平台 API |
| S6 | 快速預覽（Space 預覽文字/圖片） | P2 | |

### 3.6 自動化與系統整合（System）

| # | 功能 | 優先級 | 備註 |
|---|---|---|---|
| Y1 | 目錄監控自動刷新（`notify`） | P1 | 取代輪詢，事件去抖動 |
| Y2 | 追蹤符號連結 / 失效連結標示 | P0 | 已有基本處理 |
| Y3 | 磁碟／掛載點清單 | P1 | `sysinfo` 或平台 API |
| Y4 | 單一實例（`single-instance`） | P1 | 第二次啟動聚焦既有視窗 |
| Y5 | 視窗狀態記憶（位置、大小、`window-state`） | P1 | |
| Y6 | 檔案總管作為預設開啟程式／命令列參數開啟指定路徑 | P2 | |
| Y7 | 鍵盤快捷鍵一覽 | P2 | |
| Y8 | 網路位置瀏覽與掛載（SMB、WebDAV） | P1 | 詳見 5.6 |
| Y9 | 網路位置管理（新增／編輯／中斷連線／移除，記住常用位置） | P1 | 憑證交由系統對話框或 OS keychain |

### 3.7 品質與發佈（Quality & Release）

| # | 項目 | 優先級 | 備註 |
|---|---|---|---|
| Q1 | 錯誤處理統一化（Rust error → 友善訊息） | P0 | |
| Q2 | 單元測試（排序、格式化、路徑處理、操作邏輯） | P1 | `cargo test` / `vitest` |
| Q3 | 效能基準（1 萬 / 10 萬檔案目錄） | P1 | |
| Q4 | 三平台 CI 建置與 GitHub Releases 自動發佈（GitHub Actions） | P1 | 透過 GitHub Releases 提供下載（主要發佈管道） |
| Q5 | macOS 簽名/公證、Windows 簽章、自訂圖示 | P2 | |
| Q6 | 自動更新（`updater` plugin） | P2 | 非必要，先以 GitHub Releases 手動更新為主 |
| Q7 | 補上其他語系字典（功能穩定後） | P1 | 先完成 zh-TW，之後補 en 等語系 |

### 3.8 右鍵選單與外部程式整合（Windows 風格優勢）

> 參考 Windows 檔案總管右鍵選單的便利性：對目錄按右鍵可直接「在 VS Code 中開啟」、「在終端機開啟」等，跨平台都要做得到。

| # | 功能 | 優先級 | 備註 |
|---|---|---|---|
| C1 | 右鍵選單依情境不同（選取項目 / 空白處 / 多選） | P0 | 已在 I4；此處列選單內容 |
| C2 | 目錄右鍵：「在 VS Code 中開啟」等開發者工具 | P0 | 自動偵測 + 可自訂啟動器（C3） |
| C3 | 啟動器（Launcher）系統：名稱、圖示、程式路徑、參數模板 | P0 | 參數支援 `{path}`、`{dir}`、`{names}`、`{paths}` 佔位符；**重點是方便自訂**（選程式檔案即可新增，進階才填參數）；設定持久化 |
| C4 | 自動偵測已安裝程式 | P0 | Windows：PATH 的 `code.cmd`、`cursor`、`subl` + Registry App Paths／開始功能表捷徑；macOS：`/Applications` 與 PATH；Linux：PATH 與 `.desktop` 檔 |
| C5 | 檔案右鍵：「以...開啟」子選單（列出可用程式） | P0 | 類似 Windows「開啟方式」；可記住選擇／設為預設 |
| C6 | 目錄右鍵：「在終端機開啟」 | P0 | Windows：Windows Terminal / PowerShell / cmd；macOS：Terminal / iTerm；Linux：$TERMINAL / x-terminal-emulator |
| C7 | 「在系統檔案總管中顯示」（reveal in Finder / Explorer / Nautilus） | P0 | opener `reveal_item_in_dir` |
| C8 | 多選右鍵：一次以外部程式開啟多個路徑 | P1 | 傳遞多個參數 |
| C9 | 右鍵「複製路徑」／「以系統預設程式開啟」 | P0 | |
| C10 | 自訂啟動器管理 UI（新增／編輯／刪除／排序） | P1 | 設定頁面或右鍵選單底部「管理啟動器…」 |
| C11 | 全平台一致的便利右鍵：在 macOS（含雙指觸控／Ctrl+點擊）與 Linux 也提供像 Windows 一樣好用的自建右鍵選單 | P0 | 不整合系統 shell extension；在 FileMgrA 內自建選單，依目錄／檔案／空白處顯示不同選項 |
| C12 | 其他常見右鍵動作：加入最愛、帶入搜尋、壓縮（P2） | P2 | |

**安全與實作注意：**
- 啟動外部程式使用 `std::process::Command::new(program).args([...])`，**不要經過 shell 字串拼接**，避免路徑含空白／特殊字元或命令注入問題
- 程式偵測時檢查路徑存在性與可執行權限；Windows 注意 `.cmd` / `.exe`（`.cmd` 需透過 `cmd /C` 或直接執行）
- 若啟動器程式不存在，右鍵選單不顯示或標示停用
- 自訂啟動器設定存 JSON（`tauri-plugin-store` 或 app config 目錄），由 Rust 端驗證後再啟動

**預設啟動器範例：**

| 名稱 | 偵測指令／路徑 | 參數模板 |
|---|---|---|
| VS Code | `code` / `code.cmd` | `["{path}"]` |
| Cursor | `cursor` | `["{path}"]` |
| Sublime Text | `subl` | `["{path}"]` |
| JetBrains IDE | `idea` 等 | `["{path}"]` |
| 終端機 | 平台各自處理 | `{dir}` 為工作目錄 |
| 自訂 | 使用者指定 exe | `["{paths}"]` |

---

## 4. 後端 IPC 指令規劃

### 已實作

| 指令 | 參數 | 回傳 |
|---|---|---|
| `home_dir` | – | `String` |
| `list_dir` | `path: String` | `DirListing { path, parent, entries[] }` |

`DirEntryInfo`：`name, path, isDir, isSymlink, isHidden, size, modified, extension`

### 待實作

| 指令 | 參數 | 回傳 / 事件 |
|---|---|---|
| `get_system_dirs` | – | 家目錄、桌面、文件、下載、圖片 |
| `list_drives` | – | 磁碟／掛載點列表 |
| `mkdir` | `parent, name` | `String`（新路徑） |
| `rename` | `path, newName` | `String` |
| `delete_to_trash` | `paths[]` | – |
| `delete_permanent` | `paths[]` | – |
| `copy_files` | `sources[], destDir, conflictPolicy` | 進度事件 `op-progress`、完成事件 `op-done` |
| `move_files` | `sources[], destDir, conflictPolicy` | 同上 |
| `cancel_operation` | `opId` | – |
| `search_files` | `root, query, options` | 分批事件 `search-batch` |
| `get_file_info` | `path` | 詳細屬性 |
| `get_thumbnail` | `path, size` | base64 或暫存檔路徑 |
| `list_launchers` | – | 已偵測＋自訂的啟動器清單（含可用狀態） |
| `open_with_launcher` | `launcherId, paths[]` | –（背景啟動外部程式） |
| `open_in_terminal` | `dir` | – |
| `reveal_in_file_manager` | `path` | – |
| `list_network_locations` | – | 已設定的網路位置與目前掛載狀態 |
| `add_network_location` | `kind, name, address, ...` | 新位置（`smb`／`webdav`） |
| `mount_network_location` | `id` | 本機掛載路徑（交給 OS 掛載流程） |
| `unmount_network_location` | `id` | – |
| `remove_network_location` | `id` | – |

### 事件

| 事件名 | 用途 |
|---|---|
| `op-progress` | 檔案操作進度（目前檔、已完成/總數、位元組） |
| `op-done` | 操作完成或失敗摘要 |
| `dir-changed` | `notify` 偵測到目錄變化 |
| `search-batch` | 搜尋結果分批 |

---

## 5. 關鍵設計決策

### 5.1 大量目錄效能
- 後端 `list_dir` 回傳上限（例如先回傳 5,000 筆 + `truncated` 標記），或分頁／串流事件
- 前端使用虛擬滾動，只渲染可見列
- metadata 讀取可平行化（`rayon` 或 `tokio`），但注意 `read_dir` 本身是同步的，可放 `spawn_blocking`

### 5.2 檔案操作模型
- 一個 `OperationManager`（`State`）追蹤所有操作：`opId`、狀態、取消旗標
- 複製：先建檔、讀寫串流（`std::io::copy` 或 `tokio::fs::copy`），定期發進度事件
- 衝突策略：`Skip` / `Overwrite` / `Rename` / `Ask`（Ask 時暫停並等前端 `resolve_conflict` 回覆）
- 跨磁碟移動：偵測 `rename` 失敗（EXDEV）→ 複製再刪除
- 長路徑（Windows）：需要時加 `\\?\` 前綴

### 5.3 路徑與跨平台
- 用 `PathBuf` 串接，不要自行字串拼接
- Windows 磁碟機與 UNC 路徑、macOS/Linux 掛載點各自處理
- 隱藏檔：`.` 開頭（Unix）＋ Windows `FILE_ATTRIBUTE_HIDDEN`
- 回收桶統一用 `trash` crate
- 符號連結：列舉時不跟隨目錄連結無限遞迴（搜尋要處理 loop）

### 5.4 安全邊界
- 只開放必要 command，不做通用 shell/任意讀寫
- `opener` plugin 的 `open-path` scope 目前是 `**`；若之後要收緊，可改由自訂 `open_file` command 驗證路徑
- 前端輸入的路徑一律在 Rust 端驗證、正規化
- CSP 之後可考慮收緊（目前 `null`）

### 5.5 狀態管理（前端）
- `layout`：多欄版面設定（1／2／3／4 欄、分割方向、欄寬比例）
- `panes[]`：每個窗格有自己的 `tabs[]`，每分頁含 `currentPath`、`entries`、`selection: Set<string>`、`sortKey/sortDir`、`history`
- 檔案操作佇列狀態獨立 store，避免阻塞導航

### 5.6 網路磁碟（SMB / WebDAV）
- **策略：優先交給作業系統掛載**，掛載後就是一般目錄路徑，`list_dir` 與所有檔案操作不需特別處理。
- 各平台實作：
  - **Windows**：SMB 可直接用 UNC 路徑 `\\server\share`（無需掛載）；WebDAV 透過 WebClient／`net use` 對應磁碟機（或使用 UNC 的 WebDAV 路徑）。
  - **macOS**：`smb://` 可用 `mount_smbfs` 或 `open smb://…`（Finder 系統對話框處理憑證）；WebDAV 用 `mount_webdav`。
  - **Linux**：使用 GVfs `gio mount smb://…`、`gio mount dav://…`（使用者空間、免 root）；進階可改用 `mount.cifs`／`davfs2`。
- **UI**：側邊欄「網路位置」區塊；「新增網路位置」對話框（類型 SMB／WebDAV、顯示名稱、位址、選填帳密）；可中斷連線與移除；掛載後自動加入側邊欄並導航開啟。
- **憑證**：優先由系統對話框處理；若需儲存，使用作業系統 keychain（`keyring` crate），**不存明文**於設定檔。
- **處理狀態**：逾時、驗證失敗、主機不可達、已掛載等，回傳錯誤碼由前端顯示友善訊息。
- **注意**：網路目錄可能延遲高或間歇斷線，列出/操作需有逾時與明確失敗訊息。

### 5.7 UI/UX 設計原則（美觀簡約網頁風格）
- **風格**：現代簡約的網頁式 UI/UX，強調留白、清晰層級、細邊框、柔和圓角與輕量陰影；三平台維持一致視覺（不模仿特定原生檔案總管）。
- **Design tokens**：集中用 CSS 變數管理色彩、間距（4px 網格）、圓角、字級、陰影、動畫時間；支援淺／深色主題並跟隨系統。
- **排版**：`system-ui` 搭配平台中文字型 fallback；數字欄位用 `tabular-nums`；檔名過長省略並以 tooltip 輔助。
- **元件**：Toolbar、Sidebar、Breadcrumb、PaneGrid（可拖拉分割的 Q-Dir 多欄）、PaneTabs、ContextMenu、Popover、Dialog、Toast、ProgressBar、StatusBar。
- **互動細節**：明確的 hover／active／focus-visible 狀態；右鍵選單支援鍵盤操作；120–180ms 平滑過場並尊重 `prefers-reduced-motion`；按鈕與清單有一致間距與視覺回饋。
- **無障礙**：足夠對比、ARIA 屬性、完整鍵盤操作。
- **圖示**：統一線性 SVG 圖示風格（如 Lucide 風格），不混用。
- **視窗適應**：視窗縮小時多欄可自動調整或提供快速切回單欄。

### 5.8 國際化（i18n）
- 使用 `svelte-i18n`，字典放 `src/lib/i18n/locales/<locale>.json`；**所有 UI 字串必須走 key，禁止硬編碼**。
- 第一階段只提供 `zh-TW`（繁體中文，預設），架構預留 `en`、`zh-CN`、`ja` 等語系檔；功能穩定後再補翻譯（Q7）。
- 日期、時間、數字、檔案大小使用 `Intl` API 依語系格式化。
- 語系選擇器放在設定中，初始可跟隨系統語言（預設 `zh-TW`）。
- **Rust 端錯誤**：回傳錯誤碼 + 參數（例如 `{ code: "E_NOT_FOUND", params: {...} }`），由前端翻譯成當前語系訊息，避免後端硬編碼中文。

---

## 6. 里程碑規劃

> 估時以單人、兼職開發為準，可依實際情況調整。

### M0：基礎骨架 ✅（已完成）
- [x] Tauri 2 + SvelteKit SPA 專案建立
- [x] `home_dir`、`list_dir` 指令
- [x] 基本列表 UI、鍵盤導航、淺/深色主題
- [x] Git 初始化與初始提交
- **驗收**：`pnpm tauri dev` 可瀏覽家目錄、進出資料夾、開啟檔案

### M1：MVP 檔案總管（約 1–2 週）
- [ ] 重構前端目錄結構與型別化 `api` 層
- [ ] 建立 i18n 架構（`svelte-i18n`、`zh-TW` 字典、UI 字串全面抽取）
- [ ] 麵包屑路徑、前進/後退歷史
- [ ] 側邊欄（系統目錄、磁碟清單）
- [ ] 多選（Ctrl/Shift/Ctrl+A）、右鍵選單
- [ ] 右鍵選單基本開啟方式：系統預設開啟、在系統檔案總管顯示、在終端機開啟、複製路徑
- [ ] 欄位排序、即時篩選
- [ ] 虛擬滾動
- [ ] 檔案操作：新增資料夾、重新命名、複製、移動、回收桶刪除、衝突處理
- [ ] 操作進度事件 + 簡單進度條
- **驗收**：不用終端機即可完成日常檔案管理（瀏覽、開啟、複製、移動、改名、刪除）

### M2：體驗強化（約 1–2 週）
- [ ] Q-Dir 風格多欄版面：1／2／3／4 欄、垂直／水平分割、欄寬拖拉調整
- [ ] 每欄獨立分頁（新增／關閉／切換／拖曳排序），跨欄拖放
- [ ] 網路位置（SMB／WebDAV）：新增、掛載瀏覽、中斷連線、移除
- [ ] UI/UX 整體美化（design tokens、統一元件樣式、過場動畫、無障礙）
- [ ] `notify` 目錄監控自動刷新
- [ ] 拖放（內部搬移 + OS 拖入）
- [ ] 縮圖與系統圖示、圖示檢視
- [ ] 外部程式啟動器：VS Code／Cursor／Sublime 等自動偵測、自訂啟動器、目錄右鍵「在 VS Code 中開啟」
- [ ] 檔案「以...開啟」子選單（記憶預設程式）
- [ ] 自訂啟動器管理 UI
- [ ] 檔案屬性對話框
- [ ] 設定持久化（視圖、排序、隱藏檔、視窗狀態）
- [ ] 單一實例
- **驗收**：操作流暢接近系統內建檔案總管；可在 1–4 欄與每欄分頁間靈活工作（Q-Dir 風格）；可瀏覽 SMB／WebDAV 網路位置；在 macOS 上也有像 Windows 一樣便利的右鍵選單

### M3：搜尋與進階（約 1–2 週）
- [ ] 遞迴搜尋（可取消、分批結果）
- [ ] 快速預覽（Space）
- [ ] 復原（簡單操作堆疊）
- [ ] 磁碟剩餘空間、狀態列強化
- [ ] 快捷鍵一覽
- **驗收**：可在大目錄快速搜尋並預覽常見檔案

### M4：品質與發佈（約 1 週）
- [ ] 錯誤處理統一化
- [ ] 單元測試覆蓋核心邏輯
- [ ] 效能基準與優化
- [ ] 三平台 CI 與打包（MSI/NSIS、DMG、AppImage/deb/rpm）
- [ ] GitHub Actions 自動建立 GitHub Release 並上傳安裝檔
- [ ] 自訂 App 圖示
- [ ] 補上其他語系字典（`en` 等；功能穩定後）
- **驗收**：三平台均可從 GitHub Releases 下載安裝並正常運作

### M5：發佈後（選做）
- [ ] 簽名／公證／自動更新
- [ ] 插件式預覽
- [ ] 主題自訂

---

## 7. 風險與注意事項

| 風險 | 影響 | 對策 |
|---|---|---|
| Linux WebKitGTK 與 WebView2 渲染差異 | UI 跑版、功能異常 | 盡早於 Linux 實測；避免依賴瀏覽器專有 API |
| 大目錄（>10 萬檔）讀取卡頓 | 體驗差 | `list_dir` 分批/上限 + 虛擬滾動 + `spawn_blocking` |
| 跨磁碟移動、權限不足、檔案被鎖定 | 操作失敗 | 明確錯誤訊息、部分成功回報、衝突策略 |
| Windows 長路徑／保留名稱 | 操作異常 | 路徑正規化、`\\?\` 前綴、合法名稱檢查 |
| 檔案操作中中途取消或崩潰 | 留下半成品 | 暫存檔名 + 完成後 rename、清除策略 |
| macOS 簽名／Linux 依賴 | 無法發佈 | CI 各平台建置、文件化依賴（`webkit2gtk-4.1` 等） |
| 符號連結迴圈（搜尋） | 無限遞迴 | `ignore`/`walkdir` 的 follow_links 設定與 loop 偵測 |
| 重複檔案系統編碼問題（非 UTF-8 檔名） | 檔名顯示亂碼 | Unix 用 `OsStr` 保留、`to_string_lossy` 僅供顯示 |
| 外部程式偵測不到（安裝在非標準路徑、Windows `.cmd` 啟動器） | 右鍵開啟失敗 | 多來源偵測（PATH／常見路徑／Registry）、允許手動指定路徑、啟動失敗給明確訊息 |
| 外部程式啟動的參數注入／特殊字元 | 安全性 | 不使用 shell，以 `Command::new` + 參數陣列傳遞路徑 |
| SMB／WebDAV 掛載差異、憑證與網路延遲 | 網路位置不可用或卡住 | 交給 OS 掛載、憑證用系統對話框／OS keychain、逾時與友善錯誤碼 |
| 多欄多分頁狀態同步複雜 | 狀態錯亂、效能下降 | 以「窗格 → 分頁」階層建模，每分頁獨立 store；虛擬滾動只渲染可見欄 |

---

## 8. 已確認決策

| 項目 | 決定 |
|---|---|
| **UI 風格** | 美觀簡約的網頁式 UI/UX（現代桌面 app 質感、淺／深色主題、一致跨平台） |
| **語言 / i18n** | 需要多語系架構；先做繁體中文（`zh-TW`）字典，等功能完善後再補其他語系字典 |
| **分欄與分頁** | 參考 Q-Dir：可選雙欄／四欄（亦支援 1／3 欄）、垂直或水平分割，且每欄可有自己的分頁 |
| **網路磁碟** | 支援 SMB／WebDAV（Windows、macOS、Linux 三平台） |
| **發佈管道** | GitHub Releases 即可（不需官網；自動更新之後再評估） |
| **啟動器清單** | 先維持精簡預設（VS Code、Cursor、Sublime、JetBrains、終端機、自訂），**重點是方便自訂** |
| **右鍵便利性** | 指的是在 macOS（及全平台）自建右鍵選單也能像 Windows 一樣方便（目錄右鍵開 VS Code／終端機等）；不整合系統 shell extension |

> 以上決策已同步反映在功能清單、架構設計與里程碑中。

---

## 9. 目前進度總覽

| 里程碑 | 狀態 |
|---|---|
| M0 基礎骨架 | ✅ 完成 |
| M1 MVP | ⬜ 未開始 |
| M2 體驗強化 | ⬜ 未開始 |
| M3 搜尋與進階 | ⬜ 未開始 |
| M4 品質與發佈 | ⬜ 未開始 |
| M5 發佈後 | ⬜ 未開始 |
