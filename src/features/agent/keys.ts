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

/** How long a card that just came up leaves the keys that answer it alone. */
export const FRESH_MS = 500;

/** Whether a key came too soon to be meant for a card: a second press for the card before it would
 *  answer this one unseen. `since`: when the card showed up, or took the keyboard by itself. */
export function tooSoon(e: Key, since: number, now: number): boolean {
  if (now - since >= FRESH_MS || composing(e)) return false;
  // (these press the focused button with any modifier)
  if (e.key === "Enter" || e.key === " ") return true;
  return !e.ctrlKey && !e.altKey && !e.metaKey && (e.key === "Escape" || /^[1-9]$/.test(e.key));
}

/** Whether a key that would confirm a dialog or take a row of a list is left over from the press that
 *  opened it: held down, or a second press right after. `since`: when it showed up. */
export const leftOver = (e: Key, since: number, now: number): boolean => (!!e.repeat && (e.key === "Enter" || e.key === " ")) || tooSoon(e, since, now);

/** Whether a question has been there long enough for a yes (a click too) to be meant for it. `since`:
 *  when all of it could be seen; null: not yet. */
export const settled = (since: number | null, now: number): boolean => since != null && now - since >= FRESH_MS;

/** What Esc does in a chat, when nothing in it took the key: refuse the call that waits for a yes
 *  (`waiting`), else stop the agent; twice in a row with nothing going on, go back to an earlier
 *  message. `last`: when the Esc before it was (0 = none). */
export function escape(e: Key, chat: { busy: boolean; empty: boolean; waiting?: boolean }, last: number, now: number): { act: "deny" | "stop" | "back" | null; last: number } {
  if (e.key !== "Escape" || composing(e) || e.shiftKey || e.ctrlKey || e.altKey || e.metaKey || e.repeat) return { act: null, last };
  if (chat.waiting) return { act: "deny", last: 0 };
  if (chat.busy) return { act: "stop", last: 0 };
  if (!chat.empty) return { act: null, last: 0 };
  return last && now - last <= TWICE_MS ? { act: "back", last: 0 } : { act: null, last: now };
}
