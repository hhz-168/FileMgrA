// 編譯 Windows 搜尋服務 filemgr-searchd，並放到 Tauri externalBin 需要的位置
// （src-tauri/binaries/filemgr-searchd-<target-triple>.exe）。非 Windows 直接略過。
import { execFileSync } from "node:child_process";
import { copyFileSync, mkdirSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

if (process.platform !== "win32") process.exit(0);

const root = join(dirname(fileURLToPath(import.meta.url)), "..");

function hostTriple() {
  const out = execFileSync("rustc", ["-vV"], { encoding: "utf8" });
  const line = out.split(/\r?\n/).find((l) => l.startsWith("host:"));
  if (!line) throw new Error("無法從 `rustc -vV` 取得 host target triple");
  return line.slice("host:".length).trim();
}

const triple = process.env.TAURI_ENV_TARGET_TRIPLE || hostTriple();
const host = hostTriple();
const args = [
  "build",
  "--release",
  "--manifest-path",
  join(root, "searchd", "Cargo.toml"),
  "--bin",
  "filemgr-searchd",
];
if (triple !== host) args.push("--target", triple);

execFileSync("cargo", args, { stdio: "inherit" });

const built = join(
  root,
  "searchd",
  "target",
  ...(triple !== host ? [triple] : []),
  "release",
  "filemgr-searchd.exe",
);
const outDir = join(root, "src-tauri", "binaries");
mkdirSync(outDir, { recursive: true });
const dest = join(outDir, `filemgr-searchd-${triple}.exe`);
copyFileSync(built, dest);
console.log(`[prepare-searchd] ${dest}`);
