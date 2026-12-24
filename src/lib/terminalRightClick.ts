export type TerminalMouseTrackingMode = "none" | "x10" | "vt200" | "drag" | "any";
export type TerminalRightClickAction = "copy" | "paste" | "pass-through";

export interface TerminalRightClickState {
  hasSelection: boolean;
  mouseTrackingMode: TerminalMouseTrackingMode;
  shiftKey: boolean;
}

/**
 * Windows Terminal-style right click:
 * - selection present: copy it (caller clears the selection afterwards)
 * - no selection: paste
 * - a full-screen program owns the mouse (vim/tmux mouse mode): plain
 *   right click belongs to that program; Shift+right click still does
 *   copy/paste.
 */
export function decideTerminalRightClick(
  state: TerminalRightClickState
): TerminalRightClickAction {
  if (state.mouseTrackingMode !== "none" && !state.shiftKey) {
    return "pass-through";
  }
  return state.hasSelection ? "copy" : "paste";
}

/**
 * Copy-on-select used to default on and was persisted as true for existing
 * users. Migrate that legacy value to off once; after the marker is saved,
 * an explicit user opt-in is respected again.
 */
export function resolveShellCopyOnSelect(
  savedValue: unknown,
  migrationDone: unknown
): { enabled: boolean; migrationPending: boolean } {
  if (migrationDone === true) {
    return { enabled: savedValue === true, migrationPending: false };
  }
  return { enabled: false, migrationPending: true };
}
