import assert from "node:assert/strict";
import test from "node:test";
import {
  formatTerminalDropPaths,
  terminalDropKindForProfile,
} from "./terminalDropPaths.ts";

test("PowerShell quotes spaces and doubles single quotes", () => {
  assert.deepEqual(
    formatTerminalDropPaths(["C:\\My Files\\it's here.txt"], "powershell"),
    { text: "'C:\\My Files\\it''s here.txt' ", unsupported: [] }
  );
  assert.equal(
    formatTerminalDropPaths(["C:\\plain\\file.txt"], "powershell").text,
    "C:\\plain\\file.txt "
  );
});

test("cmd quotes spaces and special characters with double quotes", () => {
  assert.equal(
    formatTerminalDropPaths(["C:\\My Files\\a&b.txt"], "cmd").text,
    '"C:\\My Files\\a&b.txt" '
  );
});

test("WSL converts drive paths and quotes POSIX-style", () => {
  assert.equal(
    formatTerminalDropPaths(["C:\\My Files\\it's.txt"], "wsl").text,
    "'/mnt/c/My Files/it'\\''s.txt' "
  );
  assert.equal(
    formatTerminalDropPaths(["\\\\wsl.localhost\\Ubuntu\\home\\ken\\a b.txt"], "wsl").text,
    "'/home/ken/a b.txt' "
  );
});

test("Git Bash converts drive and UNC paths", () => {
  assert.equal(
    formatTerminalDropPaths(["D:\\work dir\\file.txt"], "git-bash").text,
    "'/d/work dir/file.txt' "
  );
  assert.equal(
    formatTerminalDropPaths(["\\\\server\\share\\a b.txt"], "git-bash").text,
    "'//server/share/a b.txt' "
  );
});

test("POSIX and fish quote single quotes for their shell", () => {
  assert.equal(
    formatTerminalDropPaths(["/Users/ken/it's here.txt"], "posix").text,
    "'/Users/ken/it'\\''s here.txt' "
  );
  assert.equal(
    formatTerminalDropPaths(["/home/ken/it's here.txt"], "fish").text,
    "'/home/ken/it\\'s here.txt' "
  );
});

test("multiple paths keep selection order and each is quoted", () => {
  assert.equal(
    formatTerminalDropPaths(
      ["C:\\a b\\one.txt", "C:\\plain.txt", "D:\\two words\\two.txt"],
      "powershell"
    ).text,
    "'C:\\a b\\one.txt' C:\\plain.txt 'D:\\two words\\two.txt' "
  );
});

test("UNC works for Windows shells and serial, but not generic WSL", () => {
  const unc = "\\\\server\\share\\a b.txt";
  assert.equal(formatTerminalDropPaths([unc], "powershell").text, `'${unc}' `);
  assert.equal(formatTerminalDropPaths([unc], "cmd").text, `"${unc}" `);
  assert.equal(formatTerminalDropPaths([unc], "serial").text, `${unc} `);
  assert.deepEqual(formatTerminalDropPaths([unc], "wsl"), {
    text: "",
    unsupported: [unc],
  });
});

test("remote schemes and line breaks are rejected without dropping local paths", () => {
  const result = formatTerminalDropPaths(
    [
      "sftp://example.com/home/ken/file.txt",
      "C:\\ok.txt",
      "smb://server/share/file.txt",
      "webdav://example.com/file.txt",
      "C:\\bad\nname.txt",
    ],
    "powershell"
  );
  assert.equal(result.text, "C:\\ok.txt ");
  assert.deepEqual(result.unsupported, [
    "sftp://example.com/home/ken/file.txt",
    "smb://server/share/file.txt",
    "webdav://example.com/file.txt",
    "C:\\bad\nname.txt",
  ]);
});

test("profile ids map to drop formatting kinds", () => {
  assert.equal(terminalDropKindForProfile("pwsh", true), "powershell");
  assert.equal(terminalDropKindForProfile("powershell", true), "powershell");
  assert.equal(terminalDropKindForProfile("cmd", true), "cmd");
  assert.equal(terminalDropKindForProfile("git-bash", true), "git-bash");
  assert.equal(terminalDropKindForProfile("wsl:Ubuntu", true), "wsl");
  assert.equal(terminalDropKindForProfile("unix:zsh", false), "posix");
  assert.equal(terminalDropKindForProfile("unix:fish", false), "fish");
  assert.equal(terminalDropKindForProfile(null, true), "powershell");
  assert.equal(terminalDropKindForProfile(null, false), "posix");
});
