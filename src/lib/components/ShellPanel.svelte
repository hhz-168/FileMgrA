<script lang="ts">
  import { onDestroy, onMount, tick } from "svelte";
  import { t } from "svelte-i18n";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { Terminal } from "@xterm/xterm";
  import { FitAddon } from "@xterm/addon-fit";
  import "@xterm/xterm/css/xterm.css";
  import { api, toAppError, type SerialPortInfo, type ShellProfile } from "$lib/api";
  import { app } from "$lib/state/app.svelte";
  import Icon from "./Icon.svelte";

  type TabKind = "shell" | "serial";
  type ShellTab = {
    id: string;
    kind: TabKind;
    title: string;
    exited: boolean;
  };

  const BAUD_RATES = [
    300, 1200, 2400, 4800, 9600, 14400, 19200, 38400, 57600, 115200, 230400, 460800, 921600,
  ];

  let tabs = $state<ShellTab[]>([]);
  let activeId = $state<string | null>(null);
  let menuOpen = $state(false);
  let profiles = $state<ShellProfile[]>([]);

  const defaultProfile = $derived(
    profiles.find((profile) => profile.id === app.shellDefaultProfile) ?? profiles[0] ?? null
  );
  const elevatedProfiles = $derived(profiles.filter((profile) => profile.canElevate));
  let serialFormOpen = $state(false);
  let ports = $state<SerialPortInfo[]>([]);
  let portsLoading = $state(false);
  let serialError = $state("");
  let connecting = $state(false);

  // Serial 連線表單（PuTTY 式參數）
  let formPort = $state("");
  let formBaud = $state("115200");
  let formCustomBaud = $state("");
  let formDataBits = $state(8);
  let formParity = $state("none");
  let formStopBits = $state(1);
  let formFlow = $state("none");

  const terminals = new Map<string, { term: Terminal; fit: FitAddon }>();
  let seq = 0;
  let bodyEl = $state<HTMLDivElement | null>(null);
  const unlisteners: UnlistenFn[] = [];
  // 事件訂閱就緒前不自動開 shell，避免 PTY prompt 在 listen 註冊前輸出而遺失
  let listenersReady = $state(false);
  // 終端機尚未建立時先緩衝輸出，建立後補寫（spawn/掛載競態）
  const pendingOutput = new Map<string, Uint8Array[]>();
  const pendingExit = new Set<string>();

  function nextFrame(): Promise<void> {
    return new Promise((resolve) => requestAnimationFrame(() => resolve()));
  }

  function decodeBase64(data: string): Uint8Array {
    const binary = atob(data);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
    return bytes;
  }

  function createTerminal(tab: ShellTab) {
    const host = document.getElementById(`shell-term-${tab.id}`);
    if (!host || terminals.has(tab.id)) return;
    const term = new Terminal({
      cursorBlink: true,
      fontSize: 13,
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
    term.loadAddon(fit);
    term.open(host);
    term.onData((data) => {
      void api.terminalWrite(tab.id, data).catch(() => {});
    });
    terminals.set(tab.id, { term, fit });
    const buffered = pendingOutput.get(tab.id);
    if (buffered) {
      pendingOutput.delete(tab.id);
      for (const chunk of buffered) term.write(chunk);
    }
    if (pendingExit.delete(tab.id)) {
      term.writeln(`\r\n\x1b[90m${$t("shell.processExited")}\x1b[0m`);
    }
  }

  async function ensureTerminal(tab: ShellTab) {
    // host 可能尚未掛載/版面未定：等 tick + frame 重試，避免建立失敗後永遠空白
    for (let attempt = 0; attempt < 10 && !terminals.has(tab.id); attempt++) {
      await tick();
      await nextFrame();
      createTerminal(tab);
    }
  }

  function fitActive() {
    if (!activeId || !app.shellPanelOpen) return;
    const entry = terminals.get(activeId);
    if (!entry) return;
    const host = document.getElementById(`shell-term-${activeId}`);
    // 面板剛開啟版面未定時尺寸可能是 0，此時 fit 會把終端機縮成看不見
    if (!host || host.clientWidth === 0 || host.clientHeight === 0) return;
    try {
      entry.fit.fit();
    } catch {
      return;
    }
    entry.term.refresh(0, entry.term.rows - 1);
    void api.terminalResize(activeId, entry.term.cols, entry.term.rows).catch(() => {});
  }

  async function fitActiveSoon() {
    await tick();
    await nextFrame();
    fitActive();
  }

  async function activate(id: string) {
    activeId = id;
    await fitActiveSoon();
    terminals.get(id)?.term.focus();
  }

  async function loadProfiles() {
    try {
      profiles = await api.terminalListShellProfiles();
    } catch {
      profiles = [];
    }
  }

  async function newShellTab(profile?: ShellProfile | null) {
    menuOpen = false;
    const chosen = profile ?? defaultProfile;
    const id = `term-${++seq}`;
    const tab: ShellTab = {
      id,
      kind: "shell",
      title: chosen?.label ?? $t("shell.shell"),
      exited: false,
    };
    tabs = [...tabs, tab];
    activeId = id;
    await ensureTerminal(tab);
    await fitActiveSoon();
    const entry = terminals.get(id);
    const cwd = app.getActiveTab()?.path ?? null;
    try {
      const label = await api.terminalSpawnShell(
        id,
        chosen?.id ?? app.shellDefaultProfile,
        cwd,
        entry?.term.cols ?? 80,
        entry?.term.rows ?? 24
      );
      tabs = tabs.map((item) => (item.id === id ? { ...item, title: label } : item));
    } catch (err) {
      entry?.term.writeln(`\r\n\x1b[31m${toAppError(err).message}\x1b[0m`);
      tabs = tabs.map((item) => (item.id === id ? { ...item, exited: true } : item));
    }
    // spawn 後版面可能才穩定，再 fit 一次同步 PTY 尺寸並重繪 prompt
    await fitActiveSoon();
    entry?.term.focus();
  }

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

  async function toggleMenu() {
    menuOpen = !menuOpen;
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
    const id = `term-${++seq}`;
    const title = `${formPort} · ${baud}`;
    const tab: ShellTab = { id, kind: "serial", title, exited: false };
    tabs = [...tabs, tab];
    activeId = id;
    await ensureTerminal(tab);
    await fitActiveSoon();
    try {
      await api.terminalSpawnSerial(id, {
        port: formPort,
        baudRate: baud,
        dataBits: formDataBits,
        parity: formParity,
        stopBits: formStopBits,
        flowControl: formFlow,
      });
      serialFormOpen = false;
      terminals.get(id)?.term.writeln(
        `\x1b[32m${$t("shell.serialConnected", { values: { port: formPort, baud } })}\x1b[0m`
      );
      terminals.get(id)?.term.focus();
    } catch (err) {
      // 開啟失敗（port 被占用等）：留在表單顯示錯誤，移除剛建的分頁
      serialError = toAppError(err).message;
      terminals.get(id)?.term.dispose();
      terminals.delete(id);
      tabs = tabs.filter((item) => item.id !== id);
      activeId = tabs[tabs.length - 1]?.id ?? null;
    } finally {
      connecting = false;
    }
  }

  function closeTab(id: string) {
    void api.terminalKill(id).catch(() => {});
    terminals.get(id)?.term.dispose();
    terminals.delete(id);
    pendingOutput.delete(id);
    pendingExit.delete(id);
    const index = tabs.findIndex((tab) => tab.id === id);
    tabs = tabs.filter((tab) => tab.id !== id);
    if (activeId === id) {
      const next = tabs[Math.min(index, tabs.length - 1)];
      activeId = next?.id ?? null;
      if (next) void activate(next.id);
    }
    if (tabs.length === 0) app.setShellPanelOpen(false);
  }

  // 拖曳上緣調整面板高度（VS Code 式）
  function startDrag(event: PointerEvent) {
    event.preventDefault();
    const startY = event.clientY;
    const startHeight = app.shellPanelHeight;
    const onMove = (move: PointerEvent) => {
      app.setShellPanelHeight(startHeight + (startY - move.clientY), false);
      fitActive();
    };
    const onUp = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      app.setShellPanelHeight(app.shellPanelHeight, true);
      fitActive();
    };
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
  }

  // 面板開啟且尚無分頁時自動開一個 shell（VS Code 行為）；
  // 必須等事件訂閱就緒，否則 prompt 輸出會在 listen 註冊前遺失
  $effect(() => {
    if (listenersReady && app.shellPanelOpen && tabs.length === 0 && !serialFormOpen) {
      void newShellTab();
    }
    if (app.shellPanelOpen && activeId) {
      void fitActiveSoon();
    }
  });

  // ResizeObserver 跟隨 bodyEl（面板開關/元素更換時重新綁定，尺寸變化即 refit）
  $effect(() => {
    if (!bodyEl) return;
    const observer = new ResizeObserver(() => fitActive());
    observer.observe(bodyEl);
    return () => observer.disconnect();
  });

  onMount(async () => {
    void loadProfiles();
    unlisteners.push(
      await listen<{ id: string; data: string }>("terminal-output", (event) => {
        const bytes = decodeBase64(event.payload.data);
        const entry = terminals.get(event.payload.id);
        if (entry) {
          entry.term.write(bytes);
        } else {
          const buffered = pendingOutput.get(event.payload.id) ?? [];
          buffered.push(bytes);
          // 上限約 1MB，避免異常時無限累積
          let total = buffered.reduce((sum, chunk) => sum + chunk.length, 0);
          while (total > 1024 * 1024 && buffered.length > 1) {
            total -= buffered.shift()!.length;
          }
          pendingOutput.set(event.payload.id, buffered);
        }
      })
    );
    unlisteners.push(
      await listen<{ id: string }>("terminal-exit", (event) => {
        const tab = tabs.find((item) => item.id === event.payload.id);
        if (!tab || tab.exited) return;
        tabs = tabs.map((item) =>
          item.id === tab.id ? { ...item, exited: true } : item
        );
        const entry = terminals.get(tab.id);
        if (entry) {
          entry.term.writeln(`\r\n\x1b[90m${$t("shell.processExited")}\x1b[0m`);
        } else {
          pendingExit.add(tab.id);
        }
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

<!-- 面板常駐掛載、關閉時隱藏：避免 {#if} 卸載銷毀 xterm DOM 後重開空白 -->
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
          <div
            class="shell-tab"
            class:active={tab.id === activeId}
            class:exited={tab.exited}
            role="tab"
            aria-selected={tab.id === activeId}
            tabindex="0"
            onclick={() => void activate(tab.id)}
            onkeydown={(event) => {
              if (event.key === "Enter" || event.key === " ") void activate(tab.id);
            }}
          >
            <Icon name={tab.kind === "serial" ? "plug" : "terminal"} size={13} />
            <span class="tab-title">{tab.title}</span>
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

    <div class="panel-body" bind:this={bodyEl}>
      {#each tabs as tab (tab.id)}
        <div
          id="shell-term-{tab.id}"
          class="term-host"
          class:hidden={tab.id !== activeId}
        ></div>
      {/each}
      {#if tabs.length === 0 && !serialFormOpen}
        <div class="empty">{$t("shell.empty")}</div>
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

  .term-host {
    position: absolute;
    inset: 0;
    padding: 4px 0 4px 8px;
  }

  .term-host.hidden {
    visibility: hidden;
    pointer-events: none;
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
