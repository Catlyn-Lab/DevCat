// The keyboard of a DevCat Agent chat, apart from the view so it can be tested (in
// model.check.ts): what a key means given where the focus is and what the chat does.
import type { AgentPolicy } from "../../lib/types";

/** Two Esc this close together are one gesture. */
export const TWICE_MS = 600;

const CYCLE: AgentPolicy[] = ["plan", "ask", "auto-edit"];
/** Shift+Tab: Plan → Ask first → Auto-edit → Plan. Full access is only in the menu, and leaving it
 *  goes to the strictest. */
export const nextPolicy = (p: AgentPolicy): AgentPolicy => CYCLE[(CYCLE.indexOf(p) + 1) % CYCLE.length];

type Key = { key: string; shiftKey: boolean; ctrlKey: boolean; altKey: boolean; metaKey: boolean; repeat?: boolean; keyCode?: number; isComposing?: boolean };

/** A key that belongs to the input method (choosing characters): never ours. WebKit sends the one
 *  that ends the composition after it, marked only by its code. */
export const composing = (e: Key) => !!e.isComposing || e.keyCode === 229;

// (Shift is fine: some keyboards have the digits on it)
/** The option a number key picks on a card with `count` of them (from 0), or null. `typing`: the
 *  focus is in a text field, where digits are text. */
export function numberKey(e: Key, count: number, typing: boolean): number | null {
  if (typing || composing(e) || e.ctrlKey || e.altKey || e.metaKey || e.repeat || !/^[1-9]$/.test(e.key)) return null;
  const n = Number(e.key) - 1;
  return n < count ? n : null;
}

/** What Esc does in a chat, when nothing in it took the key: stop the agent; twice in a row with
 *  nothing going on, go back to an earlier message. `last`: when the Esc before it was (0 = none). */
export function escape(e: Key, chat: { busy: boolean; empty: boolean }, last: number, now: number): { act: "stop" | "back" | null; last: number } {
  if (e.key !== "Escape" || composing(e) || e.shiftKey || e.ctrlKey || e.altKey || e.metaKey || e.repeat) return { act: null, last };
  if (chat.busy) return { act: "stop", last: 0 };
  if (!chat.empty) return { act: null, last: 0 };
  return last && now - last <= TWICE_MS ? { act: "back", last: 0 } : { act: null, last: now };
}
