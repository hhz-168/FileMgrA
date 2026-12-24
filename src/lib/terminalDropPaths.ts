export type TerminalDropKind =
  | "powershell"
  | "cmd"
  | "wsl"
  | "git-bash"
  | "posix"
  | "fish"
  | "serial";

export interface TerminalDropFormatResult {
  /** Text to paste into the terminal, including one trailing space. */
  text: string;
  /** Paths that cannot be represented safely in the target terminal. */
  unsupported: string[];
}

const REMOTE_SCHEME = /^[a-z][a-z0-9+.-]*:\/\//i;
const WINDOWS_DRIVE = /^([a-zA-Z]):(?:[\\/](.*))?$/;
const UNC_PATH = /^(?:\\\\|\/\/)([^\\/]+)[\\/]([^\\/]+)(?:[\\/](.*))?$/;

function isRemoteScheme(path: string): boolean {
  return REMOTE_SCHEME.test(path.trim());
}

function hasLineBreak(path: string): boolean {
  return /[\r\n]/.test(path);
}

function normalizeWindowsPath(path: string): string {
  const trimmed = path.trim();
  const unc = trimmed.match(UNC_PATH);
  if (unc) {
    const rest = unc[3] ? `\\${unc[3].replace(/\//g, "\\")}` : "";
    return `\\\\${unc[1]}\\${unc[2]}${rest}`;
  }
  const drive = trimmed.match(WINDOWS_DRIVE);
  if (drive) {
    const rest = drive[2] ? `\\${drive[2].replace(/\//g, "\\")}` : "\\";
    return `${drive[1].toUpperCase()}:${rest}`;
  }
  return trimmed.replace(/\//g, "\\");
}

function quotePowerShell(path: string): string {
  if (/^[A-Za-z0-9_@%+=:.\/\\-]+$/.test(path)) return path;
  return `'${path.replace(/'/g, "''")}'`;
}

function quoteCmd(path: string): string {
  if (!/[\s&()[\]{}^=;!'+,`~%<>|"]/.test(path)) return path;
  // A double quote cannot occur in a Windows file name. Doubling it is the
  // least surprising fallback if a caller nevertheless supplies one.
  return `"${path.replace(/"/g, '""')}"`;
}

function quotePosix(path: string): string {
  if (/^[A-Za-z0-9_@%+=:,.\/-]+$/.test(path)) return path;
  return `'${path.replace(/'/g, "'\\''")}'`;
}

function quoteFish(path: string): string {
  if (/^[A-Za-z0-9_@%+=:,.\/-]+$/.test(path)) return path;
  return `'${path.replace(/\\/g, "\\\\").replace(/'/g, "\\'")}'`;
}

function windowsDriveToPosix(path: string, prefix: string): string | null {
  const drive = path.trim().match(WINDOWS_DRIVE);
  if (!drive) return null;
  const rest = (drive[2] ?? "").replace(/\\/g, "/");
  return `${prefix}${drive[1].toLowerCase()}${rest ? `/${rest}` : "/"}`;
}

function convertForWsl(path: string): string | null {
  const drivePath = windowsDriveToPosix(path, "/mnt/");
  if (drivePath) return drivePath;

  const unc = path.trim().match(UNC_PATH);
  if (unc && /^(?:wsl\.localhost|wsl\$)$/i.test(unc[1])) {
    // \\wsl.localhost\<distro>\home\user -> /home/user
    const rest = (unc[3] ?? "").replace(/\\/g, "/");
    return rest ? `/${rest}` : "/";
  }
  if (unc) return null;
  return path.trim();
}

function convertForGitBash(path: string): string | null {
  const drivePath = windowsDriveToPosix(path, "/");
  if (drivePath) return drivePath;

  const unc = path.trim().match(UNC_PATH);
  if (unc) {
    const rest = unc[3] ? `/${unc[3].replace(/\\/g, "/")}` : "";
    return `//${unc[1]}/${unc[2]}${rest}`;
  }
  return path.trim();
}

function formatOne(path: string, kind: TerminalDropKind): string | null {
  const trimmed = path.trim();
  if (!trimmed || isRemoteScheme(trimmed) || hasLineBreak(trimmed)) return null;

  switch (kind) {
    case "powershell":
      return quotePowerShell(normalizeWindowsPath(trimmed));
    case "cmd":
      return quoteCmd(normalizeWindowsPath(trimmed));
    case "serial":
      return normalizeWindowsPath(trimmed);
    case "wsl": {
      const converted = convertForWsl(trimmed);
      return converted ? quotePosix(converted) : null;
    }
    case "git-bash": {
      const converted = convertForGitBash(trimmed);
      return converted ? quotePosix(converted) : null;
    }
    case "fish":
      if (WINDOWS_DRIVE.test(trimmed) || UNC_PATH.test(trimmed)) return null;
      return quoteFish(trimmed);
    case "posix":
      if (WINDOWS_DRIVE.test(trimmed) || UNC_PATH.test(trimmed)) return null;
      return quotePosix(trimmed);
  }
}

/**
 * Format dropped paths for insertion at the terminal prompt. The result is
 * never terminated by Enter; callers paste it and leave execution to the user.
 */
export function formatTerminalDropPaths(
  paths: string[],
  kind: TerminalDropKind
): TerminalDropFormatResult {
  const formatted: string[] = [];
  const unsupported: string[] = [];

  for (const path of paths) {
    const value = formatOne(path, kind);
    if (value === null) unsupported.push(path);
    else formatted.push(value);
  }

  return {
    text: formatted.length > 0 ? `${formatted.join(" ")} ` : "",
    unsupported,
  };
}

export function terminalDropKindForProfile(
  profileId: string | null | undefined,
  isWindows: boolean
): TerminalDropKind {
  const id = (profileId ?? "").toLowerCase();
  if (id === "pwsh" || id === "powershell") return "powershell";
  if (id === "cmd") return "cmd";
  if (id === "git-bash") return "git-bash";
  if (id.startsWith("wsl:")) return "wsl";
  if (id === "unix:fish") return "fish";
  if (id.startsWith("unix:")) return "posix";
  return isWindows ? "powershell" : "posix";
}
