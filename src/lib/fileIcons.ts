// 副檔名／檔名 → 檔案類型圖示對照
// 設計原則：
// 1. 純同步查表（O(1)），不涉及 IPC、非同步或圖片解碼，避免影響清單滾動與操作速度。
// 2. 圖示為內嵌 Lucide 風格線性 SVG，僅以類別色區分類型，不依賴外部資源。
// 3. 只針對目前可視範圍內的列呼叫，虛擬滾動下成本可忽略；副檔名結果另有 Map 快取。

export type FileIconDef = {
  paths?: string[];
  circles?: [number, number, number][];
  rects?: [number, number, number, number, number][];
};

export type FileIconSpec = {
  icon: string;
  /** null 代表沿用父層的 currentColor（未知類型） */
  color: string | null;
};

const FILE_BASE = "M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8z";
const FILE_FOLD = "M14 2v6h6";

export const FILE_ICON_DEFS: Record<string, FileIconDef> = {
  file: { paths: [FILE_BASE, FILE_FOLD] },
  "file-text": { paths: [FILE_BASE, FILE_FOLD, "M8 13h8", "M8 17h8"] },
  "file-pdf": { paths: [FILE_BASE, FILE_FOLD, "M8 13h8", "M8 17h5"] },
  "file-doc": { paths: [FILE_BASE, FILE_FOLD, "M9 13h6", "M9 17h6"] },
  "file-code": { paths: [FILE_BASE, FILE_FOLD, "m10 12.5-2 2.5 2 2.5", "m14 12.5 2 2.5-2 2.5"] },
  table: {
    paths: [
      "M3 5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z",
      "M3 9h18",
      "M9 3v18",
    ],
  },
  presentation: {
    paths: ["M8 21h8", "M12 17v4"],
    rects: [[2, 4, 20, 13, 2]],
  },
  braces: {
    paths: [
      "M8 3H7a2 2 0 0 0-2 2v5a2 2 0 0 1-2 2 2 2 0 0 1 2 2v5a2 2 0 0 0 2 2h1",
      "M16 21h1a2 2 0 0 0 2-2v-5c0-1.1.9-2 2-2a2 2 0 0 1-2-2V5a2 2 0 0 0-2-2h-1",
    ],
  },
  picture: {
    paths: ["M21 15l-5-5L5 21"],
    circles: [[8.5, 8.5, 1.5]],
    rects: [[3, 3, 18, 18, 2]],
  },
  music: {
    paths: ["M9 18V5l12-2v13"],
    circles: [[6, 18, 3], [18, 16, 3]],
  },
  video: {
    paths: ["m10 9 5 3-5 3z"],
    rects: [[2, 4, 20, 16, 2]],
  },
  box: {
    paths: [
      "M21 8a2 2 0 0 0-1-1.73l-7-4a2 2 0 0 0-2 0l-7 4A2 2 0 0 0 3 8v8a2 2 0 0 0 1 1.73l7 4a2 2 0 0 0 2 0l7-4A2 2 0 0 0 21 16Z",
      "m3.3 7 8.7 5 8.7-5",
      "M12 22V12",
    ],
  },
  font: { paths: ["M6 20 12 4l6 16", "M8.5 14h7"] },
  app: {
    paths: ["M3 9h18"],
    rects: [[3, 4, 18, 16, 2]],
  },
  database: {
    paths: [
      "M3 5c0-1.7 4-3 9-3s9 1.3 9 3-4 3-9 3-9-1.3-9-3z",
      "M3 5v14c0 1.7 4 3 9 3s9-1.3 9-3V5",
      "M3 12c0 1.7 4 3 9 3s9-1.3 9-3",
    ],
  },
  disc: { circles: [[12, 12, 9], [12, 12, 2.5]] },
  key: { circles: [[7.5, 15.5, 4]], paths: ["M10.5 12.5 20 3", "M16 7l3 3", "M13 10l2 2"] },
  link: {
    paths: [
      "M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71",
      "M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71",
    ],
  },
};

type IconGroup = {
  icon: string;
  color: string;
  /** 以空白分隔的副檔名列表（小寫） */
  exts: string;
};

const GROUPS: IconGroup[] = [
  { icon: "file-pdf", color: "#e05252", exts: "pdf" },
  { icon: "file-doc", color: "#4e77d9", exts: "doc docx docm dot dotx rtf odt pages wps wpd" },
  { icon: "file-text", color: "#8b93a1", exts: "txt text md markdown mdx log rst adoc asciidoc org nfo tex bib" },
  { icon: "table", color: "#4ca866", exts: "xls xlsx xlsm xlsb xlt xltx csv tsv ods numbers et" },
  { icon: "presentation", color: "#e08a3c", exts: "ppt pptx pptm pps ppsx pot potx odp key" },
  {
    icon: "file-code",
    color: "#4a8fe0",
    exts:
      "ts tsx js jsx mjs cjs svelte vue rs py pyw java kt kts groovy scala " +
      "c h cpp cxx cc hpp hh hxx cs fs vb go rb php pl pm lua r dart swift m mm " +
      "sh bash zsh fish ksh bat cmd ps1 psm1 html htm xhtml xml xsl xslt css scss sass less styl " +
      "asm s nasm wasm ex exs erl hrl hs clj cljs cljc edn elm zig nim jl",
  },
  {
    icon: "braces",
    color: "#7a8ff0",
    exts: "json jsonc json5 yaml yml toml ini cfg conf config env properties lock plist reg",
  },
  {
    icon: "picture",
    color: "#3aa6a0",
    exts:
      "png jpg jpeg jpe jfif gif webp bmp ico cur tif tiff svg heic heif avif " +
      "raw cr2 cr3 nef arw dng orf raf psd psb ai eps xcf sketch fig",
  },
  {
    icon: "music",
    color: "#b06ad9",
    exts: "mp3 wav wave flac aac ogg oga m4a m4b wma opus aiff aif mid midi amr ape alac mka",
  },
  {
    icon: "video",
    color: "#d96a9a",
    exts: "mp4 m4v mov webm mkv avi wmv flv f4v mpg mpeg mpe 3gp 3g2 m2ts mts vob ogv rm rmvb asf",
  },
  {
    icon: "box",
    color: "#d9a441",
    exts: "zip zipx rar 7z tar gz tgz bz2 tbz2 xz txz zst zstd lz lzma lzh cab arj jar war ear xpi crx",
  },
  { icon: "font", color: "#8a6fe0", exts: "ttf ttc otf woff woff2 eot fon fnt pfb pfm afm" },
  {
    icon: "app",
    color: "#e06c4c",
    exts: "exe msi msp mst com scr dll sys app appimage deb rpm pkg mpkg dmg apk aab bin",
  },
  { icon: "database", color: "#2f9e7f", exts: "db db3 sqlite sqlite3 sqlite2 sql mdb accdb ldb dbf kdbx" },
  { icon: "disc", color: "#6b7a90", exts: "iso img vhd vhdx vmdk vdi qcow qcow2 cue vcd nrg mdf mds toast cdr" },
  { icon: "key", color: "#c9a441", exts: "pem crt cer der key p12 pfx pub asc gpg pgp" },
  { icon: "link", color: "#4a8fe0", exts: "lnk url webloc desktop alias" },
];

/** 特殊檔名（小寫）→ 類型覆寫，用於無副檔名或副檔名無法表達語意的檔案 */
const SPECIAL_FILES: [string, string][] = [
  ["dockerfile", "code"],
  ["containerfile", "code"],
  ["makefile", "code"],
  ["gnumakefile", "code"],
  ["cmakelists.txt", "code"],
  ["meson.build", "code"],
  ["build.gradle", "code"],
  ["build.gradle.kts", "code"],
  [".gitignore", "config"],
  [".gitattributes", "config"],
  [".gitmodules", "config"],
  [".gitconfig", "config"],
  [".dockerignore", "config"],
  [".editorconfig", "config"],
  [".npmrc", "config"],
  [".yarnrc", "config"],
  [".nvmrc", "config"],
  [".prettierrc", "config"],
  [".prettierignore", "config"],
  [".eslintrc", "config"],
  [".eslintignore", "config"],
  [".babelrc", "config"],
  [".browserslistrc", "config"],
  [".stylelintrc", "config"],
  [".bashrc", "config"],
  [".bash_profile", "config"],
  [".zshrc", "config"],
  [".profile", "config"],
  [".vimrc", "config"],
  ["readme", "text"],
  ["license", "text"],
  ["licence", "text"],
  ["changelog", "text"],
  ["authors", "text"],
  ["notice", "text"],
  ["copying", "text"],
  ["todo", "text"],
];

const CATEGORY_SPECS: Record<string, FileIconSpec> = {
  pdf: { icon: "file-pdf", color: "#e05252" },
  doc: { icon: "file-doc", color: "#4e77d9" },
  text: { icon: "file-text", color: "#8b93a1" },
  code: { icon: "file-code", color: "#4a8fe0" },
  config: { icon: "braces", color: "#7a8ff0" },
};

// 由 GROUPS 建立副檔名 → spec 的查表
const EXT_SPECS = new Map<string, FileIconSpec>();
for (const group of GROUPS) {
  const spec: FileIconSpec = { icon: group.icon, color: group.color };
  for (const ext of group.exts.split(" ")) {
    if (ext) EXT_SPECS.set(ext, spec);
  }
}

const SPECIAL_SPECS = new Map<string, FileIconSpec>();
for (const [name, category] of SPECIAL_FILES) {
  const spec = CATEGORY_SPECS[category];
  if (spec) SPECIAL_SPECS.set(name, spec);
}

const FALLBACK: FileIconSpec = { icon: "file", color: null };
const ENV_PREFIX_SPEC = CATEGORY_SPECS.config;

/** 以副檔名快取解析結果，避免同一資料夾大量同類型檔案重複查表 */
const extCache = new Map<string, FileIconSpec>();

export function resolveFileIcon(name: string, extension: string | null): FileIconSpec {
  const lowerName = name.toLowerCase();
  // 特殊檔名優先（例如 CMakeLists.txt、Dockerfile、.gitignore、.env.local）
  const special = SPECIAL_SPECS.get(lowerName);
  if (special) return special;
  if (lowerName === ".env" || lowerName.startsWith(".env.")) return ENV_PREFIX_SPEC;

  let ext = extension?.toLowerCase();
  if (!ext) {
    const dot = lowerName.lastIndexOf(".");
    // 開頭為點的是隱藏檔名（如 .bashrc），不視為副檔名
    if (dot > 0) ext = lowerName.slice(dot + 1);
  }
  if (!ext) return FALLBACK;

  const cached = extCache.get(ext);
  if (cached) return cached;
  const spec = EXT_SPECS.get(ext) ?? FALLBACK;
  extCache.set(ext, spec);
  return spec;
}
