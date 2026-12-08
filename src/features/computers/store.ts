// Computers state: the paired computers, their connection state and the dialogs. Followed from the
// backend's "computer-conn" / "computer-pair" events (src-tauri/src/computers.rs).
import { listen } from "@tauri-apps/api/event";
import { create } from "zustand";
import { computersApi, type Computer, type ConnEvent } from "./api";

export interface ConnInfo {
  state: "connecting" | "online" | "offline";
  error?: string | null;
  /** The computer removed this one: pair again. */
  denied?: boolean;
}

interface ComputersStore {
  computers: Computer[];
  conn: Record<string, ConnInfo>;
  loaded: boolean;
  /** "Add a computer" dialog; `again`: the computer being paired again (its name is shown). */
  adding: { again?: Computer } | null;
  /** "New terminal…" dialog: the computer. */
  newTerminal: Computer | null;
  /** Pairing progress: waiting for the other side's user to click Allow. */
  pairStage: { stage: string; hostName?: string } | null;
  load: () => Promise<void>;
  set: (computers: Computer[]) => void;
}

export const useComputers = create<ComputersStore>((set) => ({
  computers: [],
  conn: {},
  loaded: false,
  adding: null,
  newTerminal: null,
  pairStage: null,
  load: async () => {
    const computers = await computersApi.list().catch(() => [] as Computer[]);
    set((s) => ({ computers, loaded: true, conn: { ...s.conn, ...Object.fromEntries(computers.filter((c) => c.online && !s.conn[c.id]).map((c) => [c.id, { state: "online" as const }])) } }));
  },
  set: (computers) => set({ computers }),
}));

/** The state to show for a computer: removed there, else the connection's, else offline. */
export type Shown = "online" | "connecting" | "offline" | "removed";
export function shownState(c: Computer, conn: ConnInfo | undefined): Shown {
  if (conn?.denied) return "removed";
  return conn?.state ?? (c.online ? "online" : "offline");
}

let started = false;
/** Subscribe once per window. */
export function startComputers() {
  if (started) return;
  started = true;
  void useComputers.getState().load();
  void listen<ConnEvent>("computer-conn", (e) => {
    const c = e.payload;
    useComputers.setState((s) => ({ conn: { ...s.conn, [c.computer]: { state: c.state, error: c.error, denied: c.denied } } }));
    // what the computer told us on connecting (name, access) is saved: read it again
    if (c.state === "online") void useComputers.getState().load();
  });
  void listen<{ stage: string; hostName?: string }>("computer-pair", (e) => {
    useComputers.setState({ pairStage: e.payload.stage === "done" ? null : e.payload });
  });
}
