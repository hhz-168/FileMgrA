import assert from "node:assert/strict";
import test from "node:test";
import {
  decideTerminalRightClick,
  resolveShellCopyOnSelect,
} from "./terminalRightClick.ts";

test("selection present copies", () => {
  assert.equal(
    decideTerminalRightClick({ hasSelection: true, mouseTrackingMode: "none", shiftKey: false }),
    "copy"
  );
});

test("no selection pastes", () => {
  assert.equal(
    decideTerminalRightClick({ hasSelection: false, mouseTrackingMode: "none", shiftKey: false }),
    "paste"
  );
});

test("mouse tracking program keeps plain right click", () => {
  for (const mouseTrackingMode of ["x10", "vt200", "drag", "any"] as const) {
    assert.equal(
      decideTerminalRightClick({ hasSelection: true, mouseTrackingMode, shiftKey: false }),
      "pass-through"
    );
    assert.equal(
      decideTerminalRightClick({ hasSelection: false, mouseTrackingMode, shiftKey: false }),
      "pass-through"
    );
  }
});

test("shift overrides mouse tracking for copy and paste", () => {
  assert.equal(
    decideTerminalRightClick({ hasSelection: true, mouseTrackingMode: "any", shiftKey: true }),
    "copy"
  );
  assert.equal(
    decideTerminalRightClick({ hasSelection: false, mouseTrackingMode: "any", shiftKey: true }),
    "paste"
  );
});

test("legacy copy-on-select true migrates to off once", () => {
  assert.deepEqual(resolveShellCopyOnSelect(true, undefined), {
    enabled: false,
    migrationPending: true,
  });
  assert.deepEqual(resolveShellCopyOnSelect(undefined, undefined), {
    enabled: false,
    migrationPending: true,
  });
});

test("explicit copy-on-select opt-in is respected after migration", () => {
  assert.deepEqual(resolveShellCopyOnSelect(true, true), {
    enabled: true,
    migrationPending: false,
  });
  assert.deepEqual(resolveShellCopyOnSelect(false, true), {
    enabled: false,
    migrationPending: false,
  });
});
