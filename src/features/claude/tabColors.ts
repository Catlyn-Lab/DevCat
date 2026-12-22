// Background tints for AI chat tabs (#283), to tell sessions apart. Pure: which tab has which color
// (the store is ./tabColorsStore.ts; `pnpm check:tab-colors`).
//
// A color belongs to a session, by its id, so the session reopened after a restart has it again. A
// chat without an id yet (nothing launched, or an agent that has none) holds it by tab until there
// is one.

export const TAB_COLORS = [
  { id: "red", name: "Red", hex: "#ef4444" },
  { id: "orange", name: "Orange", hex: "#f97316" },
  { id: "yellow", name: "Yellow", hex: "#eab308" },
  { id: "green", name: "Green", hex: "#22c55e" },
  { id: "teal", name: "Teal", hex: "#14b8a6" },
  { id: "blue", name: "Blue", hex: "#3b82f6" },
  { id: "purple", name: "Purple", hex: "#a855f7" },
  { id: "pink", name: "Pink", hex: "#ec4899" },
] as const;

/** How strong the tint is over the tab's own background: the shown tab's a little more. Low enough
 *  that the text keeps its contrast on dark and light themes (checked in tabColors.check.ts). */
export const TINT = { active: 30, inactive: 20 } as const;

/** Sessions whose color is remembered; the longest untouched go first. */
export const MAX_SAVED = 500;

export interface TabColors {
  /** session id → color id */
  saved: Record<string, string>;
  /** tab id → color id, for a chat with no session id to keep it by */
  pending: Record<string, string>;
}

export const tabColor = (id: string | undefined) => TAB_COLORS.find((c) => c.id === id);

/** What was stored, without anything that isn't a session with a known color. */
export function parseSaved(json: string | null): Record<string, string> {
  try {
    const v: unknown = JSON.parse(json ?? "{}");
    if (!v || typeof v !== "object" || Array.isArray(v)) return {};
    return Object.fromEntries(Object.entries(v).filter(([, c]) => tabColor(c as string)) as [string, string][]);
  } catch {
    return {};
  }
}

export function colorOf(c: TabColors, tabId: string, sessionId: string | null): string | undefined {
  return (sessionId ? c.saved[sessionId] : undefined) ?? c.pending[tabId];
}

const without = (m: Record<string, string>, key: string) => {
  const { [key]: _, ...rest } = m;
  return rest;
};

/** `color` under `key`, the newest entry, keeping at most `MAX_SAVED`. */
function put(saved: Record<string, string>, key: string, color: string) {
  const next = { ...without(saved, key), [key]: color };
  const over = Object.keys(next).length - MAX_SAVED;
  return over > 0 ? Object.fromEntries(Object.entries(next).slice(over)) : next;
}

/** Give the chat a color, or (null) its usual look back. `keep`: false for a ghost chat, which
 *  leaves nothing behind. */
export function setColor(c: TabColors, tabId: string, sessionId: string | null, color: string | null, keep = true): TabColors {
  const pending = without(c.pending, tabId);
  const saved = sessionId ? without(c.saved, sessionId) : c.saved;
  if (!color) return { saved, pending };
  if (sessionId && keep) return { saved: put(saved, sessionId, color), pending };
  return { saved, pending: { ...pending, [tabId]: color } };
}

/** The chat has its session id now: what the tab held goes with the session. */
export function adopt(c: TabColors, tabId: string, sessionId: string, keep = true): TabColors {
  const color = c.pending[tabId];
  if (!color || !keep) return c;
  return { saved: put(c.saved, sessionId, color), pending: without(c.pending, tabId) };
}

/** The same running chat goes on under a new session id (Claude's `/clear`): its color comes along,
 *  unless the new one already has its own. */
export function carry(c: TabColors, from: string | null, to: string): TabColors {
  if (!from || from === to || !c.saved[from] || c.saved[to]) return c;
  return { ...c, saved: put(c.saved, to, c.saved[from]) };
}
