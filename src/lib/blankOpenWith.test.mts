import assert from "node:assert/strict";
import test from "node:test";
import { blankOpenWithTarget, isVirtualRemotePath } from "./utils.ts";

test("blank open-with targets current local directory", () => {
  const target = blankOpenWithTarget("C:\\Users\\demo\\project");
  assert.equal(target?.path, "C:\\Users\\demo\\project");
  assert.equal(target?.name, "project");
  assert.equal(target?.isDir, true);
  assert.equal(target?.extension, null);
});

test("blank open-with keeps UNC and unix paths", () => {
  assert.equal(blankOpenWithTarget("\\\\server\\share\\dir")?.isDir, true);
  assert.equal(blankOpenWithTarget("/home/demo/project")?.name, "project");
  assert.equal(blankOpenWithTarget("//home/demo")?.isDir, true);
});

test("blank open-with hidden for virtual remote directories", () => {
  for (const path of [
    "sftp://user@host/home/demo",
    "smb://server/share",
    "webdav://host/dav",
    "computer://",
    "  SFTP://user@host/x",
    "sftp:/user@host/x",
    "smb:/server/share",
    "webdav:\\\\host\\dav",
    "computer:/",
    "",
    "   ",
  ]) {
    assert.equal(blankOpenWithTarget(path), null, path);
  }
  assert.equal(isVirtualRemotePath("C:\\demo"), false);
});
