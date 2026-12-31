// Computers: other computers' DevCat that this one drives (src-tauri/src/computers.rs).
// Events (window): "computer-event" ({ computer, event, payload }: the computer's own events, e.g.
// pty-output), "computer-conn" ({ computer, state, error?, denied }), "computer-pair" ({ stage, hostName }),
// "computer-path" ({ computer, path: ConnPath | null }).
import { invoke } from "@tauri-apps/api/core";
import type { ConnectionKind, McpAccess } from "../../lib/types";

export interface Computer {
  id: string;
  /** The name given here, else the one it reports. */
  name: string;
  hostName: string;
  os: string;
  appVersion: string;
  /** What it granted this computer. */
  access: "full" | "readonly";
  lastSeen: number | null;
  online: boolean;
}

export type ConnState = "connecting" | "online" | "offline";

export interface ConnEvent {
  computer: string;
  state: ConnState;
  error?: string | null;
  /** The computer refused this one (not paired, or removed there). */
  denied?: boolean;
}

/** How the connection to a computer travels right now ("computer-path"): direct or through a relay, and the round-trip time. */
export interface ConnPath { direct: boolean; rttMs: number; relay?: string | null }

/** The computer's folder / connection lists the folder menu and the folder dialog pick from. */
export interface RemoteEntry { name: string; path: string; isDir: boolean }
export interface RemoteProject { id: string; name: string; folders?: string[] }

/** One of the user's own computers on Tailscale. `problem`: what to do on it first. */
export interface FoundComputer { name: string; os: string; ip: string; online: boolean; version: string | null; paired: boolean; asks: boolean; problem: string | null }

export const computersApi = {
  list: () => invoke<Computer[]>("computers_list"),
  pair: (link: string) => invoke<Computer>("computers_pair", { link }),
  /** The user's own computers on Tailscale, and whether DevCat answers there. */
  find: () => invoke<FoundComputer[]>("computers_find"),
  /** Ask one of them to pair, without a code: both sides show the same number. */
  ask: (ip: string) => invoke<Computer>("computers_ask", { ip }),
  rename: (id: string, name: string) => invoke<Computer[]>("computers_rename", { id, name }),
  forget: (id: string) => invoke<Computer[]>("computers_forget", { id }),
  /** Connect now; rejects with why not. */
  connect: (id: string) => invoke<void>("computers_connect", { id }),
  /** Run an allowed call there (src-tauri/src/computers.rs `CALLS`). `view`: the tab a `pty_open`,
   *  `pty_attach` or `pty_detach` is for (`viewId`): the computer stops sending when the last one leaves. */
  call: <T = unknown>(id: string, cmd: string, args?: Record<string, unknown>, view?: string) => invoke<T>("computers_call", { id, cmd, args: args ?? null, view: view ?? null }),
  /** A piece of a file of THIS computer, to copy to another one (`computers_read_local`; not a call there). */
  readLocal: (path: string, offset: number, len: number) => invoke<{ data: string; size: number; eof: boolean }>("computers_read_local", { path, offset, len }),
  /** A read-only copy of a file of that computer, to open here (`computers_open_file`: a file an agent there
   *  sent, or any file when the pairing is Full). Fetched in Rust; `fs_download` isn't in `CALLS`. */
  openFile: (id: string, path: string) => invoke<RemoteCopy>("computers_open_file", { id, path }),
  /** The connections and projects of a computer paired with full access, and what importing each would
   *  change here (src-tauri/src/conn_share.rs). Only when the user asks for it. Saves nothing. */
  pullConnections: (id: string) => invoke<SharedPreview>("computers_connections_pull", { id }),
  /** Save the ticked ones of that list. */
  applyConnections: (token: string, projects: string[], connections: { id: string; access: "off" | "there" | null }[]) =>
    invoke<{ connections: SharedDone[]; projects: SharedDone[] }>("computers_connections_apply", { token, projects, connections }),
  /** What this computer's clipboard holds (read in Rust): copied files by path, an image, or nothing. */
  clipboard: () => invoke<ClipboardSource | null>("computers_clipboard"),
};

export interface SharedChange { field: string; from: string; to: string }
export type SharedAction = "new" | "update" | "access" | "same" | "blocked";
/** A connection of another computer, as an import would save it here. */
export interface SharedConnection {
  id: string;
  name: string;
  kind: ConnectionKind;
  address: string;
  user: string;
  database: string | null;
  sslMode: string | null;
  tunnel: string | null;
  network: string | null;
  /** The driver options of a new connection; for one that is here, `changes` has them. */
  options: [string, string][];
  /** Id and name. */
  project: [string, string] | null;
  readOnly: boolean;
  /** What agents may do with it there, and here now. */
  there: McpAccess;
  here: McpAccess | null;
  action: SharedAction;
  changes: SharedChange[];
  accessOff: boolean;
  passwordAgain: boolean;
  notes: string[];
}
export interface SharedPreview {
  token: string;
  computer: string;
  projects: { id: string; name: string; action: SharedAction; changes: SharedChange[] }[];
  connections: SharedConnection[];
  leftOut: { name: string; why: string }[];
}
export interface SharedDone { id: string; name: string; error: string | null; needsPassword: boolean }

/** A copy of another computer's file made here (`computers::RemoteCopy`). */
export interface RemoteCopy {
  /** The copy on this computer. */
  path: string;
  /** Its folder. */
  root: string;
  computer: string;
  computerName: string;
  /** The file's path on that computer. */
  remotePath: string;
}

export type ClipboardSource = { kind: "files"; paths: string[] } | { kind: "image"; name: string; data: string };

/** An error from the other side or this side as text. */
export function callError(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return JSON.stringify(e);
}
