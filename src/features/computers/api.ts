// Computers: other computers' DevCat that this one drives (src-tauri/src/computers.rs).
// Events (window): "computer-event" ({ computer, event, payload }: the computer's own events, e.g.
// pty-output), "computer-conn" ({ computer, state, error?, denied }), "computer-pair" ({ stage, hostName }),
// "computer-path" ({ computer, path: ConnPath | null }).
import { invoke } from "@tauri-apps/api/core";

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

/** The computer's folder / connection lists the "New terminal…" dialog picks from. */
export interface RemoteEntry { name: string; path: string; isDir: boolean }
export interface RemoteProject { id: string; name: string; folders?: string[] }

export const computersApi = {
  list: () => invoke<Computer[]>("computers_list"),
  pair: (link: string) => invoke<Computer>("computers_pair", { link }),
  rename: (id: string, name: string) => invoke<Computer[]>("computers_rename", { id, name }),
  forget: (id: string) => invoke<Computer[]>("computers_forget", { id }),
  /** Connect now; rejects with why not. */
  connect: (id: string) => invoke<void>("computers_connect", { id }),
  /** Run an allowed call there (src-tauri/src/computers.rs `CALLS`). */
  call: <T = unknown>(id: string, cmd: string, args?: Record<string, unknown>) => invoke<T>("computers_call", { id, cmd, args: args ?? null }),
};

/** An error from the other side or this side as text. */
export function callError(e: unknown): string {
  if (typeof e === "string") return e;
  if (e && typeof e === "object" && "message" in e) return String((e as { message: unknown }).message);
  return JSON.stringify(e);
}
