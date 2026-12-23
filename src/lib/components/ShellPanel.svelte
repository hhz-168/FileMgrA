<script lang="ts">
  import { onDestroy, onMount, tick } from "svelte";
  import { t } from "svelte-i18n";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
  import { readText, writeText } from "@tauri-apps/plugin-clipboard-manager";
  import { Terminal } from "@xterm/xterm";
  import { FitAddon } from "@xterm/addon-fit";
  import { SearchAddon } from "@xterm/addon-search";
  import { WebLinksAddon } from "@xterm/addon-web-links";
  import "@xterm/xterm/css/xterm.css";
  import { api, toAppError, type SerialPortInfo, type ShellProfile } from "$lib/api";
  import { app } from "$lib/state/app.svelte";
  import Icon from "./Icon.svelte";

  type PaneKind = "shell" | "serial";
  type TermPane = {
    id: string;
    kind: PaneKind;
    title: string;
    exited: boolean;
    profileId: string | null;
  };
  type ShellTab = {
    id: string;
    panes: TermPane[];
    activePaneId: string;
    splitRatio: number;
  };
  type SerialUi = {
    hex: boolean;
    logging: boolean;
    logPath: string;
    timestamps: boolean;
    dtr: boolean;
    rts: boolean;
    sending: boolean;
    sent: number;
    total: number;
  };
  type SessionMeta = {
    cwd: string | null;
    promptReady: boolean;
    userDirty: boolean;
    lastUserInputAt: number;
  };

  const BAUD_RATES = [
    300, 1200, 2400, 4800, 9600, 14400, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
  ];

  let tabs = $state<ShellTab[]>([]);
  let activeTabId = $state<string | null>(null);
  let menuOpen = $state(false);
  let syncMenuOpen = $state(false);
  let profiles = $state<ShellProfile[]>([]);
  let serialFormOpen = $state(false);
  let ports = $state<SerialPortInfo[]>([]);
  let portsLoading = $state(false);
  let serialError = $state("");
  let connecting = $state(false);
  let searchOpen = $state(false);
  let searchText = $state("");
  let searchInput = $state<HTMLInputElement | null>(null);
  let serialUi = $state<Record<string, SerialUi>>({});

  let formPort = $state("");
  let formBaud = $state("115200");
  let formCustomBaud = $state("");
  let formDataBits = $state(8);
  let formParity = $state("none");
  let formStopBits = $state(1);
  let formFlow = $state("none");

  const terminals = new Map<
    string,
    { term: Terminal; fit: FitAddon; search: SearchAddon; lastCols: number; lastRows: number }
  >();
  const sessionMeta = new Map<string, SessionMeta>();
  let seq = 0;
  let bodyEl = $state<HTMLDivElement | null>(null);
  const unlisteners: UnlistenFn[] = [];
  let listenersReady = $state(false);
  const pendingOutput = new Map<string, Uint8Array[]>();
  const pendingExit = new Set<string>();
  // cwd 同步防迴圈：記錄自己觸發的變更，短時間內不反向觸發
  let lastTerminalDrivenNav = { path: "", at: 0 };
  let lastPaneDrivenCd = { path: "", at: 0 };
  let lastSeenPanePath = "";

  const activeTab = $derived(tabs.find((tab) => tab.id === activeTabId) ?? null);
  const activePane = $derived(
    activeTab?.panes.find((pane) => pane.id === activeTab.activePaneId) ??
      activeTab?.panes[0] ??
      null
  );
  const defaultProfile = $derived(
    profiles.find((profile) => profile.id === app.shellDefaultProfile) ?? profiles[0] ?? null
  );
  const elevatedProfiles = $derived(profiles.filter((profile) => profile.canElevate));
  const activeSerialUi = $derived(activePane ? serialUi[activePane.id] : undefined);
  const syncMode = $derived(app.shellCwdSyncMode);
  const paneFollows = $derived(syncMode === "paneFollows" || syncMode === "bidirectional");
  const terminalFollows = $derived(
    syncMode === "terminalFollows" || syncMode === "bidirectional"
  );
  // 有 shell integration（OSC cwd/prompt 標記）的 profile；其餘不自動同步、不猜
  const integrationSupported = $derived(
    !!activePane &&
      activePane.kind === "shell" &&
      !!activePane.profileId &&
      (["pwsh", "powershell", "cmd", "git-bash", "unix:bash"].includes(activePane.profileId) ||
        activePane.profileId.startsWith("wsl:"))
  );

  function nextFrame(): Promise<void> {
    return new Promise((resolve) => requestAnimationFrame(() => resolve()));
  }

  function decodeBase64(data: string): Uint8Array {
    const binary = atob(data);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  function meta(id: string): SessionMeta {
    let entry = sessionMeta.get(id);
    if (!entry) {
      entry = { cwd: null, promptReady: false, userDirty: false, lastUserInputAt: 0 };
      sessionMeta.set(id, entry);
    }
    return entry;
  }

  function defaultSerialUi(): SerialUi {
    return {
      hex: false,
      logging: false,
      logPath: "",
      timestamps: true,
      dtr: false,
      rts: false,
      sending: false,
      sent: 0,
      total: 0,
    };
  }

  function patchSerialUi(id: string, patch: Partial<SerialUi>) {
    serialUi = { ...serialUi, [id]: { ...(serialUi[id] ?? defaultSerialUi()), ...patch } };
  }

  // ---------- 路徑轉換（WSL / Git Bash / Windows） ----------
  function toWindowsPath(path: string): string {
    const wsl = path.match(/^\/mnt\/([a-zA-Z])(\/.*)?$/);
    if (wsl) return `${wsl[1].toUpperCase()}:${(wsl[2] ?? "\\").replace(/\//g, "\\")}`;
    const drive = path.match(/^\/([a-zA-Z])(\/.*)?$/);
    if (drive) return `${drive[1].toUpperCase()}:${(drive[2] ?? "\\").replace(/\//g, "\\")}`;
    return path;
  }

  function cdCommand(pane: TermPane, windowsPath: string): string {
    const id = pane.profileId ?? "";
    if (id === "pwsh" || id === "powershell") {
      return `Set-Location -LiteralPath '${windowsPath.replace(/'/g, "''")}'`;
    }
    if (id === "cmd") return `cd /d "${windowsPath}"`;
    if (id.startsWith("wsl:")) {
      const posix = windowsPath
        .replace(/^([a-zA-Z]):/, (_, d: string) => `/mnt/${d.toLowerCase()}`)
        .replace(/\\/g, "/");
      return `cd '${posix.replace(/'/g, "'\\''")}'`;
    }
    if (id === "git-bash") {
      const posix = windowsPath
        .replace(/^([a-zA-Z]):/, (_, d: string) => `/${d.toLowerCase()}`)
        .replace(/\\/g, "/");
      return `cd '${posix.replace(/'/g, "'\\''")}'`;
    }
    return `cd '${windowsPath.replace(/'/g, "'\\''")}'`;
  }

  // ---------- cwd 同步 ----------
  async function onTerminalCwd(sessionId: string, rawPath: string) {
    const windowsPath = toWindowsPath(rawPath);
    meta(sessionId).cwd = windowsPath;
    if (!paneFollows || activePane?.id !== sessionId) return;
    const paneTab = app.getActiveTab();
    if (!paneTab || paneTab.path === windowsPath) return;
    // 自己剛送 cd 觸發的回報不要再反向導航（防迴圈）
    if (lastPaneDrivenCd.path === windowsPath && Date.now() - lastPaneDrivenCd.at < 3000) return;
    try {
      const info = await api.getFileInfo(windowsPath);
      if (!info.isDir) return;
    } catch {
      return; // 路徑不存在就不跳
    }
    lastTerminalDrivenNav = { path: windowsPath, at: Date.now() };
    await app.navigate(paneTab, windowsPath);
  }

  function sendCdToActiveTerminal(manual: boolean) {
    const pane = activePane;
    const target = app.getActiveTab()?.path;
    if (!pane || pane.kind !== "shell" || !target) return;
    const entry = meta(pane.id);
    if (!manual) {
      // 自動送 cd 只在 shell integration 確認閒置於 prompt 且使用者沒打到一半時
      if (!integrationSupported || !entry.promptReady || entry.userDirty) return;
      if (entry.cwd === target) return;
      if (lastTerminalDrivenNav.path === target && Date.now() - lastTerminalDrivenNav.at < 3000) {
        return;
      }
    }
    lastPaneDrivenCd = { path: target, at: Date.now() };
    entry.promptReady = false;
    const sentAt = Date.now();
    const command = cdCommand(pane, target);
    // 文字與 Enter 分開送：同一 chunk 送入時 PSReadLine 會把整段當貼上，
    // 尾端 \r 變成換行而非 AcceptLine，指令停在 prompt 不執行（focus 後才跑）。
    // Enter 獨立成一次寫入才會被當成按鍵立即執行，不需 focus 終端機。
    void (async () => {
      try {
        await api.terminalWrite(pane.id, command);
        await new Promise((resolve) => setTimeout(resolve, 120));
        await api.terminalWrite(pane.id, "\r");
      } catch {
        return;
      }
      // 保底：700ms 後 cwd 仍未變且使用者沒有介入打字，補送一次 Enter
      setTimeout(() => {
        const current = meta(pane.id);
        if (current.cwd === target) return;
        if (current.lastUserInputAt > sentAt) return;
        if (current.promptReady) return; // 已回到 prompt（cd 已執行但失敗等），不要亂送
        void api.terminalWrite(pane.id, "\r").catch(() => {});
      }, 700);
    })();
  }

  // 窗格路徑變化 → 終端機跟隨（模式開啟時）
  $effect(() => {
    const path = app.getActiveTab()?.path ?? "";
    if (!path || path === lastSeenPanePath) return;
    const first = lastSeenPanePath === "";
    lastSeenPanePath = path;
    if (first || !terminalFollows || !app.shellPanelOpen) return;
    sendCdToActiveTerminal(false);
  });

  // ---------- 終端機建立 ----------
  function hexDump(bytes: Uint8Array): string {
    let out = "";
    for (let offset = 0; offset < bytes.length; offset += 16) {
      const slice = bytes.slice(offset, offset + 16);
      const hex = [...slice].map((b) => b.toString(16).padStart(2, "0")).join(" ");
      const ascii = [...slice]
        .map((b) => (b >= 0x20 && b < 0x7f ? String.fromCharCode(b) : "."))
        .join("");
      out += `${hex.padEnd(47)}  ${ascii}\r\n`;
    }
    return out;
  }

  function writeOutput(sessionId: string, bytes: Uint8Array) {
    const entry = terminals.get(sessionId);
    if (!entry) {
      const buffered = pendingOutput.get(sessionId) ?? [];
      buffered.push(bytes);
      let total = buffered.reduce((sum, chunk) => sum + chunk.length, 0);
      while (total > 1024 * 1024 && buffered.length > 1) {
        total -= buffered.shift()!.length;
      }
      pendingOutput.set(sessionId, buffered);
      return;
    }
    if (serialUi[sessionId]?.hex) entry.term.write(hexDump(bytes));
    else entry.term.write(bytes);
  }

  async function pasteInto(sessionId: string) {
    try {
      const text = await readText();
      if (text) terminals.get(sessionId)?.term.paste(text);
    } catch {
      // 剪貼簿無文字時忽略
    }
  }

  function adjustFontSize(delta: number) {
    const next = delta === 0 ? 13 : app.shellFontSize + delta;
    app.setShellFontSize(next);
    for (const entry of terminals.values()) entry.term.options.fontSize = app.shellFontSize;
    void fitVisibleSoon();
  }

  function createTerminal(pane: TermPane) {
    const host = document.getElementById(`shell-term-${pane.id}`);
    if (!host || terminals.has(pane.id)) return;
    const term = new Terminal({
      cursorBlink: true,
      fontSize: app.shellFontSize,
      fontFamily: "Cascadia Mono, Consolas, Menlo, monospace",
      scrollback: 5000,
      theme: {
        background: "#1e1e1e",
        foreground: "#cccccc",
        cursor: "#cccccc",
        selectionBackground: "#264f78",
      },
    });
    const fit = new FitAddon();
    const search = new SearchAddon();
    term.loadAddon(fit);
    term.loadAddon(search);
    term.loadAddon(
      new WebLinksAddon((_event, uri) => {
        void api.openDefault(uri).catch(() => {});
      })
    );
    // 檔案路徑連結（Windows 路徑與 /mnt/c/...）
    term.registerLinkProvider({
      provideLinks: (lineNumber, callback) => {
        const line = term.buffer.active.getLine(lineNumber - 1);
        if (!line) return callback(undefined);
        const text = line.translateToString(true);
        const links = [];
        const pattern = /[A-Za-z]:\\[^\s"'<>|]+|\/mnt\/[a-z]\/[^\s"'<>|]+/g;
        let match: RegExpExecArray | null;
        while ((match = pattern.exec(text)) !== null) {
          const raw = match[0].replace(/[),.;]+$/, "");
          links.push({
            text: raw,
            range: {
              start: { x: match.index + 1, y: lineNumber },
              end: { x: match.index + raw.length, y: lineNumber },
            },
            activate: () => {
              void api.openDefault(toWindowsPath(raw)).catch(() => {});
            },
          });
        }
        callback(links.length ? links : undefined);
      },
    });
    // Shell integration OSC：7/9;9 回報 cwd、133 prompt 標記
    term.parser.registerOscHandler(7, (data) => {
      try {
        const url = new URL(data);
        void onTerminalCwd(pane.id, decodeURIComponent(url.pathname));
      } catch {
        // 忽略無法解析的 OSC 7
      }
      return true;
    });
    term.parser.registerOscHandler(9, (data) => {
      if (data.startsWith("9;")) void onTerminalCwd(pane.id, data.slice(2));
      return true;
    });
    term.parser.registerOscHandler(133, (data) => {
      const entry = meta(pane.id);
      if (data.startsWith("B")) {
        entry.promptReady = true;
        entry.userDirty = false;
      } else if (data.startsWith("A") || data.startsWith("C")) {
        entry.promptReady = false;
      }
      return true;
    });
    term.open(host);
    term.onData((data) => {
      const entry = meta(pane.id);
      entry.lastUserInputAt = Date.now();
      if (data.includes("\r")) {
        entry.promptReady = false;
        entry.userDirty = false;
      } else if (data.length === 1 && data >= " ") {
        entry.userDirty = true;
      }
      void api.terminalWrite(pane.id, data).catch(() => {});
    });
    term.onSelectionChange(() => {
      if (!app.shellCopyOnSelect) return;
      const selection = term.getSelection();
      if (selection) void writeText(selection).catch(() => {});
    });
    term.attachCustomKeyEventHandler((event) => {
      if (event.type !== "keydown" || !event.ctrlKey) return true;
      const key = event.key.toLowerCase();
      if (key === "f") {
        void openSearch();
        return false;
      }
      if (key === "c" && term.hasSelection()) {
        // 有選取：Ctrl+C 複製；無選取：放行送中斷（VS Code 作法）
        void writeText(term.getSelection()).catch(() => {});
        return false;
      }
      if (key === "v") {
        void pasteInto(pane.id);
        return false;
      }
      if (key === "=" || key === "+") {
        adjustFontSize(1);
        return false;
      }
      if (key === "-") {
        adjustFontSize(-1);
        return false;
      }
      if (key === "0") {
        adjustFontSize(0);
        return false;
      }
      return true;
    });
    host.addEventListener("contextmenu", (event) => {
      event.preventDefault();
      void pasteInto(pane.id);
    });
    terminals.set(pane.id, { term, fit, search, lastCols: 0, lastRows: 0 });
    const buffered = pendingOutput.get(pane.id);
    if (buffered) {
      pendingOutput.delete(pane.id);
      for (const chunk of buffered) writeOutput(pane.id, chunk);
    }
    if (pendingExit.delete(pane.id)) {
      term.writeln(`\r\n\x1b[90m${$t("shell.processExited")}\x1b[0m`);
    }
  }

  async function ensureTerminal(pane: TermPane) {
    for (let attempt = 0; attempt < 10 && !terminals.has(pane.id); attempt++) {
      await tick();
      await nextFrame();
      createTerminal(pane);
    }
  }

  function fitPane(sessionId: string) {
    if (!app.shellPanelOpen) return;
    const entry = terminals.get(sessionId);
    if (!entry) return;
    const host = document.getElementById(`shell-term-${sessionId}`);
    if (!host || host.clientWidth === 0 || host.clientHeight === 0) return;
    try {
      entry.fit.fit();
    } catch {
      return;
    }
    entry.term.refresh(0, entry.term.rows - 1);
    // 尺寸沒變就不送 resize：反覆 resize 會讓 PSReadLine 在未 focus 時重繪清掉 prompt
    if (entry.lastCols === entry.term.cols && entry.lastRows === entry.term.rows) return;
    entry.lastCols = entry.term.cols;
    entry.lastRows = entry.term.rows;
    void api.terminalResize(sessionId, entry.term.cols, entry.term.rows).catch(() => {});
  }

  function fitVisible() {
    for (const pane of activeTab?.panes ?? []) fitPane(pane.id);
  }

  async function fitVisibleSoon() {
    await tick();
    await nextFrame();
    fitVisible();
  }
  // ---------- 分頁/分割操作 ----------
  async function activateTab(tabId: string) {
    activeTabId = tabId;
    await fitVisibleSoon();
    if (activePane) terminals.get(activePane.id)?.term.focus();
  }

  function activatePane(tabId: string, paneId: string) {
    tabs = tabs.map((tab) => (tab.id === tabId ? { ...tab, activePaneId: paneId } : tab));
    activeTabId = tabId;
  }

  async function loadProfiles() {
    try {
      profiles = await api.terminalListShellProfiles();
    } catch {
      profiles = [];
    }
  }

  async function spawnShellPane(pane: TermPane, cwd: string | null) {
    await ensureTerminal(pane);
    await fitVisibleSoon();
    const entry = terminals.get(pane.id);
    try {
      const label = await api.terminalSpawnShell(
        pane.id,
        pane.profileId,
        cwd,
        entry?.term.cols ?? 80,
        entry?.term.rows ?? 24
      );
      tabs = tabs.map((tab) => ({
        ...tab,
        panes: tab.panes.map((item) =>
          item.id === pane.id ? { ...item, title: label } : item
        ),
      }));
    } catch (err) {
      entry?.term.writeln(`\r\n\x1b[31m${toAppError(err).message}\x1b[0m`);
      markExited(pane.id);
    }
    await fitVisibleSoon();
    entry?.term.focus();
  }

  async function newShellTab(profile?: ShellProfile | null) {
    menuOpen = false;
    const chosen = profile ?? defaultProfile;
    const pane: TermPane = {
      id: `term-${++seq}`,
      kind: "shell",
      title: chosen?.label ?? $t("shell.shell"),
      exited: false,
      profileId: chosen?.id ?? app.shellDefaultProfile,
    };
    const tab: ShellTab = {
      id: `tab-${seq}`,
      panes: [pane],
      activePaneId: pane.id,
      splitRatio: 0.5,
    };
    tabs = [...tabs, tab];
    activeTabId = tab.id;
    await spawnShellPane(pane, app.getActiveTab()?.path ?? null);
  }

  async function splitActivePane() {
    const tab = activeTab;
    const source = activePane;
    if (!tab || !source || source.kind !== "shell" || tab.panes.length >= 2) return;
    const pane: TermPane = {
      id: `term-${++seq}`,
      kind: "shell",
      title: source.title,
      exited: false,
      profileId: source.profileId,
    };
    tabs = tabs.map((item) =>
      item.id === tab.id
        ? { ...item, panes: [...item.panes, pane], activePaneId: pane.id, splitRatio: 0.5 }
        : item
    );
    await spawnShellPane(pane, meta(source.id).cwd ?? app.getActiveTab()?.path ?? null);
  }

  function markExited(sessionId: string) {
    tabs = tabs.map((tab) => ({
      ...tab,
      panes: tab.panes.map((pane) =>
        pane.id === sessionId ? { ...pane, exited: true } : pane
      ),
    }));
  }

  function disposeSession(sessionId: string) {
    void api.terminalKill(sessionId).catch(() => {});
    terminals.get(sessionId)?.term.dispose();
    terminals.delete(sessionId);
    sessionMeta.delete(sessionId);
    pendingOutput.delete(sessionId);
    pendingExit.delete(sessionId);
    const { [sessionId]: _removed, ...rest } = serialUi;
    serialUi = rest;
  }

  function closePane(tabId: string, paneId: string) {
    const tab = tabs.find((item) => item.id === tabId);
    if (!tab) return;
    disposeSession(paneId);
    if (tab.panes.length <= 1) {
      closeTab(tabId);
      return;
    }
    const panes = tab.panes.filter((pane) => pane.id !== paneId);
    tabs = tabs.map((item) =>
      item.id === tabId ? { ...item, panes, activePaneId: panes[0].id } : item
    );
    void fitVisibleSoon();
  }

  function closeTab(tabId: string) {
    const tab = tabs.find((item) => item.id === tabId);
    if (!tab) return;
    for (const pane of tab.panes) disposeSession(pane.id);
    const index = tabs.findIndex((item) => item.id === tabId);
    tabs = tabs.filter((item) => item.id !== tabId);
    if (activeTabId === tabId) {
      const next = tabs[Math.min(index, tabs.length - 1)];
      activeTabId = next?.id ?? null;
      if (next) void activateTab(next.id);
    }
    if (tabs.length === 0) app.setShellPanelOpen(false);
  }

  function startSplitDrag(event: PointerEvent, tabId: string) {
    event.preventDefault();
    const container = (event.currentTarget as HTMLElement).parentElement;
    if (!container) return;
    const rect = container.getBoundingClientRect();
    const onMove = (move: PointerEvent) => {
      const ratio = Math.max(0.15, Math.min(0.85, (move.clientX - rect.left) / rect.width));
      tabs = tabs.map((tab) => (tab.id === tabId ? { ...tab, splitRatio: ratio } : tab));
      fitVisible();
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      void fitVisibleSoon();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  }

  // ---------- 搜尋 ----------
  async function openSearch() {
    searchOpen = true;
    await tick();
    searchInput?.focus();
    searchInput?.select();
  }

  function runSearch(backwards: boolean) {
    if (!activePane || !searchText) return;
    const search = terminals.get(activePane.id)?.search;
    if (!search) return;
    if (backwards) search.findPrevious(searchText);
    else search.findNext(searchText);
  }

  function closeSearch() {
    searchOpen = false;
    if (activePane) terminals.get(activePane.id)?.search.clearDecorations();
    if (activePane) terminals.get(activePane.id)?.term.focus();
  }

  // ---------- Serial ----------
  async function refreshPorts() {
    portsLoading = true;
    serialError = "";
    try {
      ports = await api.terminalListSerialPorts();
      if (!formPort && ports.length > 0) formPort = ports[0].name;
      if (formPort && !ports.some((p) => p.name === formPort)) {
        formPort = ports[0]?.name ?? "";
      }
    } catch (err) {
      serialError = toAppError(err).message;
      ports = [];
    } finally {
      portsLoading = false;
    }
  }

  async function openSerialForm() {
    menuOpen = false;
    serialFormOpen = true;
    await refreshPorts();
  }

  async function connectSerial() {
    const baud = formBaud === "custom" ? Number(formCustomBaud) : Number(formBaud);
    if (!formPort) {
      serialError = $t("shell.noPortSelected");
      return;
    }
    if (!Number.isFinite(baud) || baud <= 0) {
      serialError = $t("shell.invalidBaud");
      return;
    }
    connecting = true;
    serialError = "";
    const pane: TermPane = {
      id: `term-${++seq}`,
      kind: "serial",
      title: `${formPort} · ${baud}`,
      exited: false,
      profileId: null,
    };
    const tab: ShellTab = {
      id: `tab-${seq}`,
      panes: [pane],
      activePaneId: pane.id,
      splitRatio: 0.5,
    };
    tabs = [...tabs, tab];
    activeTabId = tab.id;
    patchSerialUi(pane.id, {});
    await ensureTerminal(pane);
    await fitVisibleSoon();
    try {
      await api.terminalSpawnSerial(pane.id, {
        port: formPort,
        baudRate: baud,
        dataBits: formDataBits,
        parity: formParity,
        stopBits: formStopBits,
        flowControl: formFlow,
      });
      serialFormOpen = false;
      terminals
        .get(pane.id)
        ?.term.writeln(
          `\x1b[32m${$t("shell.serialConnected", { values: { port: formPort, baud } })}\x1b[0m`
        );
      terminals.get(pane.id)?.term.focus();
    } catch (err) {
      serialError = toAppError(err).message;
      disposeSession(pane.id);
      tabs = tabs.filter((item) => item.id !== tab.id);
      activeTabId = tabs[tabs.length - 1]?.id ?? null;
    } finally {
      connecting = false;
    }
  }

  async function toggleSerialLog() {
    const pane = activePane;
    const ui = activeSerialUi;
    if (!pane || !ui) return;
    try {
      if (ui.logging) {
        await api.terminalSerialSetLog(pane.id, null, ui.timestamps);
        patchSerialUi(pane.id, { logging: false });
      } else {
        const path = await saveDialog({
          defaultPath: ui.logPath || "serial.log",
          filters: [{ name: "Log", extensions: ["log", "txt"] }],
        });
        if (!path) return;
        await api.terminalSerialSetLog(pane.id, path, ui.timestamps);
        patchSerialUi(pane.id, { logging: true, logPath: path });
      }
    } catch (err) {
      app.toast("error", toAppError(err).message);
    }
  }

  async function setSerialControl(kind: "dtr" | "rts", level: boolean) {
    const pane = activePane;
    if (!pane) return;
    try {
      await api.terminalSerialSetControl(
        pane.id,
        kind === "dtr" ? level : null,
        kind === "rts" ? level : null
      );
      patchSerialUi(pane.id, { [kind]: level });
    } catch (err) {
      app.toast("error", toAppError(err).message);
    }
  }

  async function sendSerialFile() {
    const pane = activePane;
    if (!pane) return;
    const selected = await openDialog({ multiple: false, directory: false });
    const path = Array.isArray(selected) ? selected[0] : selected;
    if (!path) return;
    try {
      patchSerialUi(pane.id, { sending: true, sent: 0, total: 0 });
      await api.terminalSerialSendFile(pane.id, path);
    } catch (err) {
      patchSerialUi(pane.id, { sending: false });
      app.toast("error", toAppError(err).message);
    }
  }

  // ---------- 面板/選單 ----------
  async function toggleMenu() {
    menuOpen = !menuOpen;
    syncMenuOpen = false;
    if (menuOpen) await loadProfiles();
  }

  async function openElevated(profile: ShellProfile) {
    menuOpen = false;
    try {
      await api.terminalOpenElevated(profile.id, app.getActiveTab()?.path ?? null);
    } catch (err) {
      app.toast("error", toAppError(err).message);
    }
  }

  function startDrag(event: PointerEvent) {
    event.preventDefault();
    const startY = event.clientY;
    const startHeight = app.shellPanelHeight;
    const onMove = (move: PointerEvent) => {
      app.setShellPanelHeight(startHeight + (startY - move.clientY), false);
      fitVisible();
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      app.setShellPanelHeight(app.shellPanelHeight, true);
      void fitVisibleSoon();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  }

  $effect(() => {
    if (listenersReady && app.shellPanelOpen && tabs.length === 0 && !serialFormOpen) {
      void newShellTab();
    }
    if (app.shellPanelOpen && activeTabId) {
      void fitVisibleSoon();
    }
  });

  $effect(() => {
    if (!bodyEl) return;
    const observer = new ResizeObserver(() => fitVisible());
    observer.observe(bodyEl);
    return () => observer.disconnect();
  });

  onMount(async () => {
    void loadProfiles();
    unlisteners.push(
      await listen<{ id: string; data: string }>("terminal-output", (event) => {
        writeOutput(event.payload.id, decodeBase64(event.payload.data));
      })
    );
    unlisteners.push(
      await listen<{ id: string }>("terminal-exit", (event) => {
        const exists = tabs.some((tab) =>
          tab.panes.some((pane) => pane.id === event.payload.id)
        );
        if (!exists) return;
        markExited(event.payload.id);
        const entry = terminals.get(event.payload.id);
        if (entry) {
          entry.term.writeln(`\r\n\x1b[90m${$t("shell.processExited")}\x1b[0m`);
        } else {
          pendingExit.add(event.payload.id);
        }
      })
    );
    unlisteners.push(
      await listen<{
        id: string;
        sent: number;
        total: number;
        done: boolean;
        cancelled: boolean;
        error: string | null;
      }>("terminal-send-progress", (event) => {
        const { id, sent, total, done, cancelled, error } = event.payload;
        patchSerialUi(id, { sent, total, sending: !done });
        if (done && error) app.toast("error", error);
        if (done && cancelled) app.toast("info", $t("shell.sendCancelled"));
        if (done && !error && !cancelled) app.toast("success", $t("shell.sendDone"));
      })
    );
    listenersReady = true;
  });

  onDestroy(() => {
    for (const unlisten of unlisteners) unlisten();
    for (const [id, entry] of terminals) {
      void api.terminalKill(id).catch(() => {});
      entry.term.dispose();
    }
    terminals.clear();
  });

</script>

<!-- 面板常駐掛載、關閉時隱藏：避免卸載銷毀 xterm DOM 後重開空白 -->
<section
  class="shell-panel"
  class:panel-hidden={!app.shellPanelOpen}
  style="height: {app.shellPanelHeight}px"
>
  <div
    class="drag-handle"
    role="separator"
    aria-orientation="horizontal"
    aria-label={$t("shell.resizeHint")}
    onpointerdown={startDrag}
  ></div>
  <div class="panel-header">
    <span class="panel-title">{$t("shell.title")}</span>
    <div class="tab-list" role="tablist">
      {#each tabs as tab (tab.id)}
        {@const pane = tab.panes.find((item) => item.id === tab.activePaneId) ?? tab.panes[0]}
        <div
          class="shell-tab"
          class:active={tab.id === activeTabId}
          class:exited={pane.exited}
          role="tab"
          aria-selected={tab.id === activeTabId}
          tabindex="0"
          onclick={() => void activateTab(tab.id)}
          onkeydown={(event) => {
            if (event.key === "Enter" || event.key === " ") void activateTab(tab.id);
          }}
        >
          <Icon name={pane.kind === "serial" ? "plug" : "terminal"} size={13} />
          <span class="tab-title">
            {pane.title}{tab.panes.length > 1 ? ` (${tab.panes.length})` : ""}
          </span>
          <button
            type="button"
            class="tab-close"
            title={$t("shell.closeTab")}
            aria-label={$t("shell.closeTab")}
            onclick={(event) => {
              event.stopPropagation();
              closeTab(tab.id);
            }}
          >
            <Icon name="x" size={12} />
          </button>
        </div>
      {/each}
    </div>

    <button
      type="button"
      class="icon-btn"
      class:active-btn={syncMode !== "off"}
      title={$t("shell.cwdSync")}
      aria-label={$t("shell.cwdSync")}
      onclick={() => {
        syncMenuOpen = !syncMenuOpen;
        menuOpen = false;
      }}
    >
      <Icon name="link" size={14} />
    </button>
    {#if syncMenuOpen}
      <button
        type="button"
        class="menu-backdrop"
        aria-label={$t("shell.cwdSync")}
        onclick={() => (syncMenuOpen = false)}
      ></button>
      <div class="sync-menu">
        <div class="menu-heading">{$t("shell.cwdSync")}</div>
        {#each [["off", "shell.syncOff"], ["paneFollows", "shell.syncPaneFollows"], ["terminalFollows", "shell.syncTerminalFollows"], ["bidirectional", "shell.syncBidirectional"]] as [mode, label] (mode)}
          <button
            type="button"
            onclick={() => {
              app.setShellCwdSyncMode(mode as typeof syncMode);
              syncMenuOpen = false;
            }}
          >
            <span class="check-slot">{syncMode === mode ? "✓" : ""}</span>
            {$t(label)}
          </button>
        {/each}
        <div class="menu-divider"></div>
        <button
          type="button"
          disabled={!activePane || activePane.kind !== "shell"}
          onclick={() => {
            sendCdToActiveTerminal(true);
            syncMenuOpen = false;
          }}
        >
          <span class="check-slot"></span>
          {$t("shell.cdToPane")}
        </button>
        {#if activePane?.kind === "shell" && !integrationSupported}
          <p class="menu-note">{$t("shell.syncUnsupported")}</p>
        {/if}
      </div>
    {/if}

    <button
      type="button"
      class="icon-btn"
      title={$t("shell.search")}
      aria-label={$t("shell.search")}
      onclick={() => void openSearch()}
    >
      <Icon name="search" size={14} />
    </button>
    <button
      type="button"
      class="icon-btn"
      title={$t("shell.split")}
      aria-label={$t("shell.split")}
      disabled={!activePane || activePane.kind !== "shell" || (activeTab?.panes.length ?? 0) >= 2}
      onclick={() => void splitActivePane()}
    >
      <Icon name="columns" size={14} />
    </button>

    <div class="new-wrap">
      <button
        type="button"
        class="icon-btn"
        title={defaultProfile
          ? `${$t("shell.newTab")} (${defaultProfile.label})`
          : $t("shell.newTab")}
        aria-label={$t("shell.newTab")}
        onclick={() => void newShellTab()}
      >
        <Icon name="plus" size={15} />
      </button>
      <button
        type="button"
        class="icon-btn chevron-btn"
        title={$t("shell.selectProfile")}
        aria-label={$t("shell.selectProfile")}
        onclick={() => void toggleMenu()}
      >
        <Icon name="chevron-down" size={13} />
      </button>
      {#if menuOpen}
        <button
          type="button"
          class="menu-backdrop"
          aria-label={$t("shell.selectProfile")}
          onclick={() => (menuOpen = false)}
        ></button>
        <div class="new-menu">
          {#each profiles as profile (profile.id)}
            <div class="menu-row">
              <button type="button" class="menu-main" onclick={() => void newShellTab(profile)}>
                <Icon name="terminal" size={14} />
                <span class="menu-label">{profile.label}</span>
                {#if defaultProfile?.id === profile.id}
                  <span class="default-badge">{$t("shell.defaultProfile")}</span>
                {/if}
              </button>
              <button
                type="button"
                class="set-default-btn"
                class:is-default={defaultProfile?.id === profile.id}
                title={$t("shell.setAsDefault")}
                aria-label={`${$t("shell.setAsDefault")}: ${profile.label}`}
                onclick={() => app.setShellDefaultProfile(profile.id)}
              >
                <Icon name="star" size={13} />
              </button>
            </div>
          {/each}
          <div class="menu-divider"></div>
          <button type="button" onclick={() => void openSerialForm()}>
            <Icon name="plug" size={14} />
            {$t("shell.newSerial")}
          </button>
          {#if elevatedProfiles.length > 0}
            <div class="menu-divider"></div>
            {#each elevatedProfiles as profile (profile.id)}
              <button
                type="button"
                title={$t("shell.elevatedHint")}
                onclick={() => void openElevated(profile)}
              >
                <Icon name="shield" size={14} />
                {$t("shell.openElevated", { values: { label: profile.label } })}
              </button>
            {/each}
          {/if}
          <div class="menu-divider"></div>
          <button
            type="button"
            onclick={() => app.setShellCopyOnSelect(!app.shellCopyOnSelect)}
          >
            <span class="check-slot">{app.shellCopyOnSelect ? "✓" : ""}</span>
            {$t("shell.copyOnSelect")}
          </button>
        </div>
      {/if}
    </div>
    <button
      type="button"
      class="icon-btn"
      title={$t("shell.closePanel")}
      aria-label={$t("shell.closePanel")}
      onclick={() => app.setShellPanelOpen(false)}
    >
      <Icon name="x" size={15} />
    </button>
  </div>

  {#if activePane?.kind === "serial" && activeSerialUi}
    <div class="serial-toolbar">
      <button
        type="button"
        class="tool-btn"
        class:on={activeSerialUi.logging}
        title={activeSerialUi.logPath}
        onclick={() => void toggleSerialLog()}
      >
        {activeSerialUi.logging ? $t("shell.logStop") : $t("shell.logStart")}
      </button>
      <label class="tool-check">
        <input
          type="checkbox"
          checked={activeSerialUi.timestamps}
          onchange={(event) =>
            patchSerialUi(activePane.id, {
              timestamps: (event.currentTarget as HTMLInputElement).checked,
            })}
        />
        {$t("shell.logTimestamps")}
      </label>
      <button
        type="button"
        class="tool-btn"
        class:on={activeSerialUi.hex}
        onclick={() => patchSerialUi(activePane.id, { hex: !activeSerialUi.hex })}
      >
        HEX
      </button>
      <button
        type="button"
        class="tool-btn"
        class:on={activeSerialUi.dtr}
        onclick={() => void setSerialControl("dtr", !activeSerialUi.dtr)}
      >
        DTR
      </button>
      <button
        type="button"
        class="tool-btn"
        class:on={activeSerialUi.rts}
        onclick={() => void setSerialControl("rts", !activeSerialUi.rts)}
      >
        RTS
      </button>
      <button
        type="button"
        class="tool-btn"
        disabled={activeSerialUi.sending}
        onclick={() => void sendSerialFile()}
      >
        {$t("shell.sendFile")}
      </button>
      {#if activeSerialUi.sending}
        <span class="send-progress">
          {activeSerialUi.total > 0
            ? `${Math.floor((activeSerialUi.sent / activeSerialUi.total) * 100)}%`
            : `${activeSerialUi.sent} B`}
        </span>
        <button
          type="button"
          class="tool-btn"
          onclick={() => void api.terminalSerialCancelSend(activePane.id)}
        >
          {$t("shell.cancelSend")}
        </button>
      {/if}
    </div>
  {/if}

  <div class="panel-body" bind:this={bodyEl}>
    {#each tabs as tab (tab.id)}
      <div class="tab-body" class:hidden={tab.id !== activeTabId}>
        {#each tab.panes as pane, index (pane.id)}
          {#if index > 0}
            <div
              class="split-divider"
              role="separator"
              aria-orientation="vertical"
              onpointerdown={(event) => startSplitDrag(event, tab.id)}
            ></div>
          {/if}
          <div
            class="term-pane"
            class:pane-active={pane.id === tab.activePaneId && tab.panes.length > 1}
            style={tab.panes.length > 1
              ? `flex: 0 0 calc(${index === 0 ? tab.splitRatio * 100 : (1 - tab.splitRatio) * 100}% - 2px)`
              : "flex: 1"}
            onfocusin={() => activatePane(tab.id, pane.id)}
            onclick={() => activatePane(tab.id, pane.id)}
            role="presentation"
          >
            <div id="shell-term-{pane.id}" class="term-host"></div>
            {#if tab.panes.length > 1}
              <button
                type="button"
                class="pane-close"
                title={$t("shell.closePane")}
                aria-label={$t("shell.closePane")}
                onclick={(event) => {
                  event.stopPropagation();
                  closePane(tab.id, pane.id);
                }}
              >
                <Icon name="x" size={12} />
              </button>
            {/if}
          </div>
        {/each}
      </div>
    {/each}
    {#if tabs.length === 0 && !serialFormOpen}
      <div class="empty">{$t("shell.empty")}</div>
    {/if}

    {#if searchOpen}
      <div class="search-box">
        <input
          bind:this={searchInput}
          bind:value={searchText}
          placeholder={$t("shell.searchPlaceholder")}
          oninput={() => runSearch(false)}
          onkeydown={(event) => {
            if (event.key === "Enter") runSearch(event.shiftKey);
            if (event.key === "Escape") closeSearch();
          }}
        />
        <button type="button" class="icon-btn" title={$t("shell.searchPrev")} onclick={() => runSearch(true)}>
          <Icon name="arrow-up" size={13} />
        </button>
        <button type="button" class="icon-btn" title={$t("shell.searchNext")} onclick={() => runSearch(false)}>
          <Icon name="arrow-down" size={13} />
        </button>
        <button type="button" class="icon-btn" title={$t("shell.searchClose")} onclick={closeSearch}>
          <Icon name="x" size={13} />
        </button>
      </div>
    {/if}

    {#if serialFormOpen}
      <div class="serial-card">
        <div class="serial-head">
          <strong>{$t("shell.serialTitle")}</strong>
          <button
            type="button"
            class="icon-btn"
            title={$t("common.cancel")}
            aria-label={$t("common.cancel")}
            onclick={() => (serialFormOpen = false)}
          >
            <Icon name="x" size={14} />
          </button>
        </div>
        <label>
          <span>{$t("shell.port")}</span>
          <span class="port-row">
            <select bind:value={formPort} disabled={portsLoading}>
              {#each ports as port (port.name)}
                <option value={port.name}>
                  {port.name}{port.description ? ` — ${port.description}` : ""}
                </option>
              {/each}
            </select>
            <button
              type="button"
              class="small-btn"
              title={$t("shell.refreshPorts")}
              onclick={() => void refreshPorts()}
            >
              <Icon name="refresh" size={13} />
            </button>
          </span>
        </label>
        {#if !portsLoading && ports.length === 0}
          <p class="hint">{$t("shell.noPorts")}</p>
        {/if}
        <div class="grid">
          <label>
            <span>{$t("shell.baudRate")}</span>
            <select bind:value={formBaud}>
              {#each BAUD_RATES as baud (baud)}
                <option value={String(baud)}>{baud}</option>
              {/each}
              <option value="custom">{$t("shell.customBaud")}</option>
            </select>
          </label>
          {#if formBaud === "custom"}
            <label>
              <span>{$t("shell.customBaud")}</span>
              <input type="number" min="1" bind:value={formCustomBaud} placeholder="115200" />
            </label>
          {/if}
          <label>
            <span>{$t("shell.dataBits")}</span>
            <select bind:value={formDataBits}>
              {#each [5, 6, 7, 8] as bits (bits)}
                <option value={bits}>{bits}</option>
              {/each}
            </select>
          </label>
          <label>
            <span>{$t("shell.parity")}</span>
            <select bind:value={formParity}>
              <option value="none">{$t("shell.parityNone")}</option>
              <option value="odd">{$t("shell.parityOdd")}</option>
              <option value="even">{$t("shell.parityEven")}</option>
            </select>
          </label>
          <label>
            <span>{$t("shell.stopBits")}</span>
            <select bind:value={formStopBits}>
              <option value={1}>1</option>
              <option value={2}>2</option>
            </select>
          </label>
          <label>
            <span>{$t("shell.flowControl")}</span>
            <select bind:value={formFlow}>
              <option value="none">{$t("shell.flowNone")}</option>
              <option value="hardware">{$t("shell.flowHardware")}</option>
              <option value="software">{$t("shell.flowSoftware")}</option>
            </select>
          </label>
        </div>
        {#if serialError}
          <p class="error">{serialError}</p>
        {/if}
        <div class="serial-actions">
          <button type="button" class="small-btn" onclick={() => (serialFormOpen = false)}>
            {$t("common.cancel")}
          </button>
          <button
            type="button"
            class="connect-btn"
            disabled={connecting || ports.length === 0}
            onclick={() => void connectSerial()}
          >
            {connecting ? $t("shell.connecting") : $t("shell.connect")}
          </button>
        </div>
      </div>
    {/if}
  </div>
</section>

<style>
  .shell-panel.panel-hidden {
    display: none;
  }

  .shell-panel {
    position: relative;
    display: flex;
    flex-direction: column;
    flex: none;
    border-top: 1px solid var(--border);
    background: #1e1e1e;
    min-height: 120px;
  }

  .drag-handle {
    position: absolute;
    top: -3px;
    left: 0;
    right: 0;
    height: 6px;
    cursor: ns-resize;
    z-index: 5;
  }

  .panel-header {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 4px 8px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border);
    color: var(--text);
  }

  .panel-title {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.08em;
    text-transform: uppercase;
    color: var(--text-muted);
    flex: none;
  }

  .tab-list {
    display: flex;
    gap: 4px;
    flex: 1;
    min-width: 0;
    overflow-x: auto;
  }

  .shell-tab {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 3px 6px 3px 10px;
    border-radius: 6px;
    font-size: 12.5px;
    color: var(--text-muted);
    cursor: pointer;
    white-space: nowrap;
    user-select: none;
  }

  .shell-tab:hover {
    background: var(--bg-hover, rgba(127, 127, 127, 0.12));
  }

  .shell-tab.active {
    background: #1e1e1e;
    color: #e8e8e8;
  }

  .shell-tab.exited .tab-title {
    text-decoration: line-through;
    opacity: 0.7;
  }

  .tab-close {
    display: inline-flex;
    border: none;
    background: transparent;
    color: inherit;
    padding: 2px;
    border-radius: 4px;
    cursor: pointer;
  }

  .tab-close:hover {
    background: rgba(127, 127, 127, 0.25);
  }

  .icon-btn {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text-muted);
    cursor: pointer;
    flex: none;
  }

  .icon-btn:hover {
    background: var(--bg-hover, rgba(127, 127, 127, 0.12));
    color: var(--text);
  }

  .new-wrap {
    position: relative;
    flex: none;
    display: flex;
    align-items: center;
  }

  .chevron-btn {
    width: 18px;
    margin-left: -4px;
  }

  .menu-backdrop {
    position: fixed;
    inset: 0;
    z-index: 19;
    border: none;
    background: transparent;
    cursor: default;
  }

  .new-menu {
    position: absolute;
    right: 0;
    bottom: calc(100% + 4px);
    z-index: 20;
    display: flex;
    flex-direction: column;
    min-width: 240px;
    max-height: min(420px, 70vh);
    overflow-y: auto;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg-panel);
    box-shadow: var(--shadow-md);
  }

  .new-menu button {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 10px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }

  .new-menu button:hover {
    background: var(--bg-hover, rgba(127, 127, 127, 0.12));
  }

  .menu-row {
    display: flex;
    align-items: center;
  }

  .menu-row .menu-main {
    flex: 1;
    min-width: 0;
  }

  .menu-label {
    flex: 1;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .default-badge {
    flex: none;
    font-size: 10.5px;
    padding: 1px 6px;
    border-radius: 8px;
    background: var(--bg-hover, rgba(127, 127, 127, 0.16));
    color: var(--text-muted);
  }

  .set-default-btn {
    flex: none;
    padding: 6px !important;
    color: var(--text-muted) !important;
    opacity: 0.45;
  }

  .set-default-btn:hover,
  .set-default-btn.is-default {
    opacity: 1;
    color: var(--accent) !important;
  }

  .menu-divider {
    height: 1px;
    margin: 4px 6px;
    background: var(--border);
  }

  .panel-body {
    position: relative;
    flex: 1;
    min-height: 0;
  }

  .tab-body {
    position: absolute;
    inset: 0;
    display: flex;
  }

  .tab-body.hidden {
    visibility: hidden;
    pointer-events: none;
  }

  .term-pane {
    position: relative;
    min-width: 0;
    height: 100%;
  }

  .term-pane.pane-active {
    box-shadow: inset 0 0 0 1px var(--accent);
  }

  .term-host {
    position: absolute;
    inset: 0;
    padding: 4px 0 4px 8px;
  }

  .split-divider {
    flex: none;
    width: 4px;
    cursor: ew-resize;
    background: var(--border);
  }

  .split-divider:hover {
    background: var(--accent);
  }

  .pane-close {
    position: absolute;
    top: 4px;
    right: 6px;
    z-index: 6;
    display: inline-flex;
    border: none;
    background: rgba(60, 60, 60, 0.7);
    color: #ccc;
    padding: 2px;
    border-radius: 4px;
    cursor: pointer;
  }

  .icon-btn.active-btn {
    color: var(--accent);
    background: var(--bg-hover, rgba(127, 127, 127, 0.16));
  }

  .icon-btn:disabled {
    opacity: 0.35;
    cursor: default;
  }

  .sync-menu {
    position: absolute;
    right: 120px;
    top: 38px;
    z-index: 30;
    display: flex;
    flex-direction: column;
    min-width: 230px;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg-panel);
    box-shadow: var(--shadow-md);
    color: var(--text);
  }

  .sync-menu button {
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 7px 10px;
    border: none;
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font-size: 13px;
    text-align: left;
    cursor: pointer;
  }

  .sync-menu button:hover:not(:disabled) {
    background: var(--bg-hover, rgba(127, 127, 127, 0.12));
  }

  .sync-menu button:disabled {
    opacity: 0.4;
    cursor: default;
  }

  .menu-heading {
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-muted);
    padding: 6px 10px 2px;
  }

  .check-slot {
    width: 14px;
    flex: none;
    text-align: center;
    color: var(--accent);
  }

  .menu-note {
    font-size: 12px;
    color: var(--text-muted);
    margin: 4px 10px 6px;
    line-height: 1.45;
  }

  .serial-toolbar {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-wrap: wrap;
    padding: 4px 8px;
    background: var(--bg-panel);
    border-bottom: 1px solid var(--border);
    color: var(--text);
    font-size: 12.5px;
  }

  .tool-btn {
    padding: 3px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font-size: 12.5px;
    cursor: pointer;
  }

  .tool-btn.on {
    background: var(--accent);
    border-color: var(--accent);
    color: #fff;
  }

  .tool-btn:disabled {
    opacity: 0.45;
    cursor: default;
  }

  .tool-check {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    color: var(--text-muted);
  }

  .send-progress {
    color: var(--text-muted);
    min-width: 44px;
  }

  .search-box {
    position: absolute;
    top: 8px;
    right: 12px;
    z-index: 16;
    display: flex;
    align-items: center;
    gap: 2px;
    padding: 4px;
    border: 1px solid var(--border);
    border-radius: 8px;
    background: var(--bg-panel);
    box-shadow: var(--shadow-md);
  }

  .search-box input {
    width: 200px;
    padding: 5px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    color: var(--text);
    font-size: 13px;
    outline: none;
  }

  .term-host :global(.xterm) {
    height: 100%;
  }

  .empty {
    display: flex;
    align-items: center;
    justify-content: center;
    height: 100%;
    color: #888;
    font-size: 13px;
  }

  .serial-card {
    position: absolute;
    top: 12px;
    left: 50%;
    transform: translateX(-50%);
    z-index: 15;
    width: min(430px, calc(100% - 24px));
    max-height: calc(100% - 24px);
    overflow-y: auto;
    padding: 14px 16px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: var(--bg-panel);
    color: var(--text);
    box-shadow: var(--shadow-md);
  }

  .serial-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin-bottom: 10px;
  }

  .serial-card label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: 12px;
    color: var(--text-muted);
    margin-bottom: 10px;
  }

  .serial-card select,
  .serial-card input {
    padding: 6px 8px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: var(--bg);
    color: var(--text);
    font-size: 13px;
    min-width: 0;
  }

  .port-row {
    display: flex;
    gap: 6px;
  }

  .port-row select {
    flex: 1;
  }

  .grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0 12px;
  }

  .hint {
    font-size: 12.5px;
    color: var(--text-muted);
    margin: 0 0 10px;
  }

  .error {
    font-size: 12.5px;
    color: #e5534b;
    margin: 0 0 10px;
    word-break: break-all;
  }

  .serial-actions {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .small-btn {
    padding: 6px 12px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: transparent;
    color: var(--text);
    font-size: 13px;
    cursor: pointer;
  }

  .connect-btn {
    padding: 6px 16px;
    border: none;
    border-radius: 6px;
    background: var(--accent);
    color: #fff;
    font-size: 13px;
    cursor: pointer;
  }

  .connect-btn:disabled {
    opacity: 0.5;
    cursor: default;
  }
</style>
