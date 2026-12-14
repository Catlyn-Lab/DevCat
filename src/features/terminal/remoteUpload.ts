// Put a file of this computer on another computer, for a terminal tab there (docs/remote-computers.md):
// ask it for its paste folder (`paste_dir`), send the bytes in pieces (`fs_upload`, as DevCat Mobile
// does) and return the file's path there, which the tab types like a local path. Tauri-free, so
// `node --experimental-strip-types --test scripts/remote-upload.test.mjs` can check it.

/** Bytes per `fs_upload` call (the host takes up to 4 MB; the phone sends 1 MB). */
export const PIECE = 1024 * 1024;

export type Call = <T = unknown>(cmd: string, args?: Record<string, unknown>) => Promise<T>;

/** What is read from: a `File` or a `Blob`. */
export interface Source { name?: string; size: number; slice(start: number, end: number): { arrayBuffer(): Promise<ArrayBuffer> } }

export function toB64(bytes: Uint8Array): string {
  let s = "";
  for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
  return btoa(s);
}

/** A file name the other computer takes (no separators, not too long), with a time stamp so two files
 *  of one name don't meet: `20261214-101500-photo.png`. */
export function uploadName(name: string, now: Date = new Date()): string {
  const clean = name.replace(/[\\/\0:*?"<>|]/g, "_").replace(/^\.+/, "").trim() || "file";
  const stamp = now.toISOString().replace(/[-:]/g, "").replace(/\..*$/, "").replace("T", "-");
  const dot = clean.lastIndexOf(".");
  const [stem, ext] = dot > 0 ? [clean.slice(0, dot), clean.slice(dot)] : [clean, ""];
  return `${stamp}-${stem.slice(0, 200 - ext.length)}${ext}`;
}

/** `dir` and `name` joined with the separator the other computer uses (a Windows one has backslashes). */
export function joinRemote(dir: string, name: string): string {
  const sep = dir.includes("\\") && !dir.includes("/") ? "\\" : "/";
  return dir.replace(/[\\/]+$/, "") + sep + name;
}

/** Send `file` into the other computer's paste folder; returns its path there. Rejects with the
 *  computer's own message (for a read-only pairing: "This device has read-only access…"). */
export async function uploadToComputer(call: Call, file: Source, name: string, progress?: (done: number, total: number) => void, now?: Date): Promise<string> {
  const dir = await call<string>("paste_dir");
  const target = uploadName(name || file.name || "file", now);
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
    if (offset > 0) await call("fs_upload_cancel", { dir, name: target }).catch(() => {});
    throw e;
  }
  return joinRemote(dir, target);
}

/** Reads a piece of a file of THIS computer (`computers_read_local`): `{ data (base64), size, eof }`. */
export type ReadLocal = (path: string, offset: number, len: number) => Promise<{ data: string; size: number; eof: boolean }>;

const fromB64 = (d: string) => Uint8Array.from(atob(d), (c) => c.charCodeAt(0));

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
