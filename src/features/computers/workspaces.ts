// What the Computers sidebar remembers per computer: the folder there, recent folders and the AI
// connection for new chats. Paths are the other computer's: never mixed with this one's recent folders.
import { create } from "zustand";

const KEY = "devcat.computers.workspaces";
const KEY_OPEN = "devcat.computers.open";
const MAX_RECENT = 10;

export interface RemoteWorkspace { cwd: string | null; recent: string[]; providerId: string | null; mode?: string }
const EMPTY: RemoteWorkspace = { cwd: null, recent: [], providerId: null };

function load<T>(key: string, fallback: T): T {
  try {
    const raw = localStorage.getItem(key);
    return raw == null ? fallback : (JSON.parse(raw) as T);
  } catch {
    return fallback;
  }
}
function save(key: string, v: unknown) {
  try { localStorage.setItem(key, JSON.stringify(v)); } catch { /* quota / private mode */ }
}

interface State {
  byId: Record<string, RemoteWorkspace>;
  /** The computer whose folder and sessions show (null: the user closed it; undefined: the first one). */
  open: string | null | undefined;
  setOpen: (id: string | null) => void;
  setCwd: (id: string, cwd: string) => void;
  forgetRecent: (id: string) => void;
  setProvider: (id: string, providerId: string) => void;
  /** Computers where Bypass permissions is chosen. Not stored: it ends when DevCat closes. */
  bypass: Record<string, boolean>;
  /** The permission choice for new and resumed chats there (`launchModes`). */
  setMode: (id: string, mode: string) => void;
  forget: (id: string) => void;
}

export const useRemoteWorkspaces = create<State>((set) => {
  // from what is stored: another window may have changed another computer's
  const change = (id: string, f: (w: RemoteWorkspace) => RemoteWorkspace) => {
    const stored = load<Record<string, RemoteWorkspace>>(KEY, {});
    const byId = { ...stored, [id]: f({ ...EMPTY, ...stored[id] }) };
    save(KEY, byId);
    set({ byId });
  };
  return {
    byId: load(KEY, {}),
    open: load(KEY_OPEN, undefined as string | null | undefined),
    setOpen: (open) => { save(KEY_OPEN, open); set({ open }); },
    setCwd: (id, cwd) => change(id, (w) => ({ ...w, cwd, recent: [cwd, ...w.recent.filter((r) => r !== cwd)].slice(0, MAX_RECENT) })),
    forgetRecent: (id) => change(id, (w) => ({ ...w, recent: w.recent.filter((r) => r === w.cwd) })),
    setProvider: (id, providerId) => change(id, (w) => ({ ...w, providerId })),
    bypass: {},
    setMode: (id, mode) => {
      set((s) => ({ bypass: { ...s.bypass, [id]: mode === "bypass" } }));
      if (mode !== "bypass") change(id, (w) => ({ ...w, mode }));
    },
    forget: (id) => {
      const { [id]: _gone, ...byId } = load<Record<string, RemoteWorkspace>>(KEY, {});
      save(KEY, byId);
      // paired again it keeps its id: it must ask again before Bypass
      set((s) => ({ byId, bypass: { ...s.bypass, [id]: false } }));
    },
  };
});

export const useRemoteWorkspace = (id: string): RemoteWorkspace => useRemoteWorkspaces((s) => s.byId[id]) ?? EMPTY;
