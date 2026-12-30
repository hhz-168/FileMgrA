import assert from "node:assert/strict";
import test from "node:test";
import {
  commonMode,
  dateRange,
  mixedBoolean,
  propertyTypeKeys,
} from "./propertiesSummary.ts";
import type { FileInfo } from "./types.ts";

function item(partial: Partial<FileInfo>): FileInfo {
  return {
    name: "x",
    path: "/x",
    isDir: false,
    isSymlink: false,
    isHidden: false,
    size: 0,
    created: null,
    modified: null,
    accessed: null,
    readonly: false,
    extension: null,
    ...partial,
  };
}

test("mixed readonly and hidden states are preserved", () => {
  assert.equal(mixedBoolean([true, true]), true);
  assert.equal(mixedBoolean([false, false]), false);
  assert.equal(mixedBoolean([true, false]), "mixed");
});

test("mixed types include folders and each extension once", () => {
  assert.deepEqual(
    propertyTypeKeys([
      item({ extension: "txt" }),
      item({ isDir: true }),
      item({ extension: "log" }),
      item({ extension: "txt" }),
      item({}),
    ]),
    ["folder", "ext:LOG", "ext:TXT", "file"]
  );
});

test("date range uses earliest and latest selected item", () => {
  assert.deepEqual(
    dateRange(
      [item({ modified: 30 }), item({ modified: null }), item({ modified: 10 })],
      "modified"
    ),
    { earliest: 10, latest: 30 }
  );
});

test("permissions show a common mode or mixed", () => {
  assert.equal(commonMode([item({ mode: "644" }), item({ mode: "644" })]), "644");
  assert.equal(commonMode([item({ mode: "644" }), item({ mode: "755" })]), "mixed");
  assert.equal(commonMode([item({}), item({})]), null);
});
