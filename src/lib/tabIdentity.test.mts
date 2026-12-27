import assert from "node:assert/strict";
import test from "node:test";
import { resolveReactiveTab } from "./tabIdentity.ts";

test("phone init load uses pane tab identity, not raw created tab", () => {
  const raw = { id: "tab-1", loading: false };
  const reactive = { id: "tab-1", loading: false };
  const panes = [{ tabs: [reactive] }];
  assert.equal(resolveReactiveTab(panes, raw), reactive);
});

test("unknown tab falls back to itself", () => {
  const tab = { id: "missing" };
  assert.equal(resolveReactiveTab([{ tabs: [{ id: "other" }] }], tab), tab);
});
