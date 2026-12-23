// What a tab's agent terminal shows now, for text DevCat types there without the user at it.
// Pure but for the map, so its rule is checked in node (review/link.check.ts).

/** The visible rows, and the same rows (character for character) without the program's own hints. */
export interface Screen { text: string; typed: string }

export interface Cell { ch: string; inverse: boolean; hint: boolean }

/** One row of a [`Screen`]: what's drawn faintly (a placeholder, a suggestion) is left out of `typed`. */
export function rowOf(cells: Cell[]): Screen {
  let text = "", typed = "";
  cells.forEach((c, i) => {
    text += c.ch;
    // (the cursor sits on a placeholder's first letter)
    typed += c.hint || (c.inverse && cells[i + 1]?.hint) ? " ".repeat(c.ch.length) : c.ch;
  });
  return { text, typed };
}

/** Is this colour (0xRRGGBB) the grey of a hint? Near black and white are a theme's text. */
export function isGrey(rgb: number): boolean {
  const r = (rgb >> 16) & 255, g = (rgb >> 8) & 255, b = rgb & 255;
  return r === g && g === b && r >= 60 && r <= 200;
}

const screens = new Map<string, () => Screen>();
const typedAt = new Map<string, number>();

/** The user typed or pasted into the terminal of tab `tabId`. */
export const noteTyping = (tabId: string) => { typedAt.set(tabId, Date.now()); };

/** Did they within the last second? What they typed may not be on the screen yet. */
/** When they last did (0: never). */
export const lastTyped = (tabId: string): number => typedAt.get(tabId) ?? 0;

export const justTyped = (tabId: string, now = Date.now()): boolean => now - (typedAt.get(tabId) ?? -Infinity) < 1000;

/** The terminal of tab `tabId` tells what's on its screen; call the result when it goes. */
export function setScreen(tabId: string, read: () => Screen): () => void {
  screens.set(tabId, read);
  return () => { if (screens.get(tabId) === read) { screens.delete(tabId); typedAt.delete(tabId); } };
}

export const screenOf = (tabId: string): Screen => screens.get(tabId)?.() ?? { text: "", typed: "" };

/** Does the program ask something a typed key or Enter would answer (a permission, a choice, trusting
 *  a folder)? Claude Code marks the chosen answer with ❯ and numbers them: "❯ 1. Yes". */
export function asksSomething(screen: string): boolean {
  return /^[\s│|]*[❯›>]\s*\d+[.)]\s/m.test(screen)
    || /\((?:y\/n|yes\/no)\)\s*[?:]?\s*$/im.test(screen)
    || /\b(?:enter|return) to (?:confirm|continue|submit|select)\b|\besc to (?:cancel|reject)\b/i.test(screen);
}

/** Did the user stop the turn with Esc? Claude Code has no hook for that, so the hooks' status stays
 *  "working" or "waiting" until the next turn. The tab's own state (its title, the user's keys) and the
 *  screen say that it's over; both have to for a moment, since a prompt is drawn before its hook runs. */
export function stopped(hook: { since: number }, tab: { working?: boolean; waiting?: boolean; since?: number } | undefined, text: string, now = Date.now(), typed = 0): boolean {
  return !!tab && !tab.working && !tab.waiting
    && now - Math.max(hook.since, tab.since ?? 0, typed) > 3000
    && !asksSomething(text) && !/\besc to interrupt\b/i.test(text);
}

/** May the user have text in Claude Code's prompt that they didn't send? Enter would send it. The
 *  prompt is the lowest "❯ …" between two lines drawn across (or in a box); not found, it may. */
export function mayHaveDraft({ text, typed }: Screen): boolean {
  const rows = text.split("\n"), own = typed.split("\n");
  const lines = rows.flatMap((r, i) => (/^\s*[╭╰]?[─━]{3,}/.test(r) ? [i] : []));
  for (let k = lines.length - 1; k > 0; k--) {
    const [from, to] = [lines[k - 1] + 1, lines[k]];
    const mark = from < to ? /^\s*[│┃|]?\s*[❯›>](?=\s|$)/.exec(rows[from]) : null;
    if (!mark) continue;
    const said = own.slice(from, to).map((r, i) => (i === 0 ? r.slice(mark[0].length) : r.replace(/^\s*[│┃|]/, "")).replace(/[│┃|]\s*$/, ""));
    return said.some((r) => r.trim() !== "");
  }
  return true;
}
