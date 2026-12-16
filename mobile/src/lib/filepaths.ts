// File paths in chat text: finding them, making them absolute against the chat's folder, and
// opening them in FileView. The computer checks every path again (`paths::check` in src-tauri).
/** A path with a folder part and a file extension: `/abs/a.ts`, `C:\x\a.ts`, `./a.ts`, `src/a.ts:12`. */
const PATH = String.raw`(?:[A-Za-z]:[\\/]|\/|\.{1,2}[\\/])?(?:[\w.@+~-]+[\\/])+[\w.@+~-]*\.[A-Za-z][A-Za-z0-9]{0,7}(?::\d+(?::\d+)?)?`;
const WHOLE = new RegExp(`^${PATH}$`);
const IN_TEXT = new RegExp(`(^|[\\s(\\["'\`])(${PATH})(?=$|[\\s)\\]"'\`,;.!?]|:(?!\\d))`, "g");
/** `example.com/page` is a web address, not a file. */
const WEB = /^(?:www\.|[\w-]+\.(?:com|org|net|io|dev|app|ai|co|id|edu|gov)\/)/i;

/** The file part of `text` when all of it is a path (no line number), else null. */
export function asPath(text: string): string | null {
  const t = text.trim();
  if (!WHOLE.test(t) || WEB.test(t)) return null;
  return t.replace(/:\d+(?::\d+)?$/, "");
}

/** `path` absolute: a relative one is joined to the chat's folder `cwd` (`.` and `..` resolved). */
export function resolvePath(path: string, cwd: string): string {
  // `~` is the home folder: the computer that opens the file expands it
  if (path === "~" || /^~[\\/]/.test(path)) return path;
  if (path.startsWith("/") || /^[A-Za-z]:[\\/]/.test(path) || !cwd) return path;
  const sep = cwd.includes("\\") && !cwd.includes("/") ? "\\" : "/";
  const base = cwd.replace(/[\\/]+$/, "");
  const drive = /^[A-Za-z]:/.exec(base)?.[0] ?? "";
  const out = base.slice(drive.length).split(/[\\/]/).filter(Boolean);
  for (const part of path.split(/[\\/]/)) {
    if (part === "" || part === ".") continue;
    if (part === "..") out.pop(); else out.push(part);
  }
  return drive + sep + out.join(sep);
}

/** The scheme of the Markdown links `linkPaths` writes. */
export const FILE_SCHEME = "devcat-file:";

/**
 * Markdown `text` with the plain-text paths made into links (`[path](devcat-file:…)`). Code spans
 * and fenced code stay as they are (a code span gets its link from the renderer), and so do links.
 */
export function linkPaths(text: string): string {
  let fenced = false;
  let prevBlank = true;
  let prevCode = false;
  return text.split("\n").map((line) => {
    const blank = line.trim() === "";
    // an indented code block: 4 spaces or a tab, after a blank line or more code (not a list item)
    const code = !blank && /^( {4}|\t)/.test(line) && (prevBlank || prevCode) && !/^\s*(?:[-*+]|\d+[.)])\s/.test(line);
    prevBlank = blank;
    prevCode = code || (blank && prevCode);
    if (/^\s*(```|~~~)/.test(line)) { fenced = !fenced; return line; }
    if (fenced || code) return line;
    return line.split(/(`[^`]*`|\[[^\]]*\]\([^)]*\)|\]\([^)]*\)|\[[^\]]*\]|<[^>]*>|https?:\/\/\S+)/).map((part, i) => {
      if (i % 2 === 1) return part;
      return part.replace(IN_TEXT, (m, pre: string, p: string) => {
        const file = asPath(p);
        return file && !/[()\s]/.test(file) ? `${pre}[${p}](${FILE_SCHEME}${encodeURI(p)})` : m;
      });
    }).join("");
  }).join("\n");
}
