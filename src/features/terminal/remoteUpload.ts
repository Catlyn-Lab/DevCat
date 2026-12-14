// Put a file of this computer on another computer, for a terminal tab there (docs/remote-computers.md):
// ask it for its paste folder (`paste_dir`), send the bytes in pieces (`fs_upload`, as DevCat Mobile
// does) and return the file's path there, which the tab types like a local path. Tauri-free, so
// `node --experimental-strip-types --test scripts/remote-upload.test.mjs` can check it.

/** Bytes per `fs_upload` call (the host takes up to 4 MB; the phone sends 1 MB). */
export const PIECE = 1024 * 1024;

export type Call = <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

/** What is read from: a `File` or a `Blob`. */
export interface Source { name?: string; size: number; slice(start: number, end: number): { arrayBuffer(): Promise<ArrayBuffer> } }

export const fromB64 = (d: string) => Uint8Array.from(atob(d), (c) => c.charCodeAt(0));

export function toB64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

/** The largest file of this computer that may be copied to another one (the same as `LOCAL_MAX` in
 *  src-tauri/src/computers.rs). */
export const LOCAL_MAX = 512 * 1024 * 1024;

/** `s` cut to at most `max` UTF-8 bytes, at a character boundary (the host refuses names over 255 bytes). */
export function cutBytes(s: string, max: number): string {
  const enc = new TextEncoder();
  let out = "";
  let bytes = 0;
  for (const ch of s) {
    const n = enc.encode(ch).length;
    if (bytes + n > max) break;
    out += ch;
    bytes += n;
  }
  return out;
}

const randomTag = () => Math.random().toString(36).slice(2, 6).padEnd(4, "0");

/** A file name the other computer takes: only `A-Z a-z 0-9 . _ -` (so nothing in it can act in a shell
 *  there), not too long (in bytes), with a time stamp and a short random tag so two files of one name
 *  don't meet: `20261214-101500-k3x9-photo.png`. */
export function uploadName(name: string, now: Date = new Date(), tag: string = randomTag()): string {
  const clean = name.replace(/[^A-Za-z0-9._-]/g, "_").replace(/^\.+/, "").trim() || "file";
  const stamp = now.toISOString().replace(/[-:]/g, "").replace(/\..*$/, "").replace("T", "-");
  const dot = clean.lastIndexOf(".");
  const [stem, ext0] = dot > 0 ? [clean.slice(0, dot), clean.slice(dot)] : [clean, ""];
  const ext = cutBytes(ext0, 32);
  return `${stamp}-${tag}-${cutBytes(stem, 200 - ext.length)}${ext}`;
}

/** `dir` and `name` joined with the separator the other computer uses (a Windows one has backslashes). */
export function joinRemote(dir: string, name: string): string {
  const sep = dir.includes("\\") && !dir.includes("/") ? "\\" : "/";
  return dir.replace(/[\\/]+$/, "") + sep + name;
}

const exists = (e: unknown) => /EXISTS:/.test(typeof e === "string" ? e : e instanceof Error ? e.message : JSON.stringify(e) ?? "");

/** Send `file` into the other computer's paste folder; returns its path there. Rejects with the
 *  computer's own message (for a read-only pairing: "This device has read-only access…"). A name that
 *  is taken (`EXISTS:`) is tried once more with a new name. */
export async function uploadToComputer(call: Call, file: Source, name: string, progress?: (done: number, total: number) => void, now?: Date, tag: () => string = randomTag): Promise<string> {
  if (file.size > LOCAL_MAX) throw new Error(`${name || file.name || "That file"} is too large to copy (over ${LOCAL_MAX / 1024 / 1024} MB)`);
  const dir = await call<string>("paste_dir");
  for (let attempt = 0; ; attempt++) {
    const target = uploadName(name || file.name || "file", now, tag());
    let offset = 0;
    try {
      do {
        const bytes = new Uint8Array(await file.slice(offset, offset + PIECE).arrayBuffer());
        const done = offset + bytes.length >= file.size;
        await call("fs_upload", { dir, name: target, offset, data: toB64(bytes), done, overwrite: false });
        offset += bytes.length;
        progress?.(offset, file.size);
      } while (offset < file.size);
    } catch (e) {
      // a taken name wrote nothing: no cancel, it would not be ours
      if (offset === 0 && exists(e)) {
        if (attempt === 0) continue;
        throw e;
      }
      await call("fs_upload_cancel", { dir, name: target }).catch(() => {});
      throw e;
    }
    return joinRemote(dir, target);
  }
}

/** Bytes of this computer's clipboard (base64, from `computers_clipboard`) as a `Source`. */
export function bytesSource(name: string, b64: string): Source {
  const bytes = fromB64(b64);
  return { name, size: bytes.length, slice: (start, end) => ({ arrayBuffer: async () => bytes.slice(start, end).buffer as ArrayBuffer }) };
}

/** Reads a piece of a file of THIS computer (`computers_read_local`): `{ data (base64), size, eof }`. */
export type ReadLocal = (path: string, offset: number, len: number) => Promise<{ data: string; size: number; eof: boolean }>;

/** A file of this computer, named by its path (dragged from DevCat's Files tree: the web view has the path,
 *  not the bytes), as a `Source` for `uploadToComputer`. Rejects with the reason if the path is not a
 *  plain local file within the size limit (a folder, an `ssh://` path, too large). */
export async function localPathSource(read: ReadLocal, path: string): Promise<Source> {
  const { size } = await read(path, 0, 0);
  const name = path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() || "file";
  return {
    name,
    size,
    slice: (start, end) => ({
      arrayBuffer: async () => {
        const bytes = fromB64((await read(path, start, end - start)).data);
        return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
      },
    }),
  };
}
