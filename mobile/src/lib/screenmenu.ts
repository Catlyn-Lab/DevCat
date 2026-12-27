// The numbered menu a terminal program shows (Claude Code's "❯ 1. Yes  2. No …"), read from the
// lines on its screen, so the phone can show it as buttons. Antigravity's menus ("> 1. Yes…", and
// lists without numbers, answered with the arrows) are read too (`agy`).
// No runtime imports: `pnpm mobile:check-menu` runs screenmenu.check.ts with plain node.

export interface MenuOption {
  /** What to press. */
  n: string;
  label: string;
  /** The lines under the label. */
  description: string;
  /** The program has this one selected. */
  current: boolean;
  /** What picks it, when that isn't its number (a list without numbers). */
  keys?: string;
  /** A checkbox (several can be picked), and whether it's ticked; null = a plain option. */
  checked: boolean | null;
}
export interface ScreenMenu {
  /** What the program asks: the lines above the options. */
  question: string;
  options: MenuOption[];
  /** The question may go on above what could be read: the screen has to be looked at before answering. */
  cut: boolean;
  /** What goes on from a menu of checkboxes, when that isn't the right arrow. */
  submit?: string;
  /** The program now takes a typed answer (Antigravity's "Write-in"). */
  writing?: boolean;
}

const OPTION = /^[\s│|]*(❯|›|>)?\s*(\d{1,2})[.)]\s+(.+?)[\s│|]*$/;
const PROMPT = /^[\s│|]*[❯›>](\s|$)/;
/** Where a dialog or the message box starts. Not the dashed line (╌) around a diff inside a dialog. */
const RULE = /^[\s╭╰├]*[─━═]{8,}/;
const DASHES = /^[\s│|]*╌{8,}/;
const BOX = /^\[\s*([^\]\s]?)\s*\]\s*/;
/** The hint under a menu ("Enter to select · Esc to cancel"). */
const HINT = /\b(enter to|esc to|tab to|to navigate|to cancel|to amend)\b/i;
/** The steps of several questions ("←  ☐ Auth  ✔ Submit  →"). */
const STEPS = /^←.*→$/;
/** Without the line that starts a dialog, what's above is the chat too: only this much of it. */
const LOOSE_LINES = 14;

const bare = (l: string) => l.replace(/^[\s│|]+|[\s│|]+$/g, "");
const indent = (l: string) => l.length - l.replace(/^[\s│|]+/, "").length;

/** The hint of an Antigravity list: it's moved in with the arrows and answered with Enter. */
const AGY_LIST = /↑\/↓ Navigate\b.*\benter (Confirm|Select)\b/;

/** What's asked above the option on row `first`: up to the line that starts the dialog. */
function questionAbove(lines: string[], first: number): { question: string; cut: boolean } {
  let top = first - 1;
  while (top >= 0 && !RULE.test(lines[top])) top--;
  const cut = top < 0;
  const above = lines.slice(cut ? Math.max(0, first - LOOSE_LINES) : top + 1, first).filter((l) => !DASHES.test(l)).map(bare).filter((t) => !STEPS.test(t));
  return { question: above.join("\n").replace(/\n{3,}/g, "\n\n").trim(), cut };
}

/** Antigravity's list without numbers ("> Yes, I trust this folder / No, exit"): the lines over its
 *  hint, one of them marked. */
function readList(lines: string[]): ScreenMenu | null {
  let end = lines.length - 1;
  while (end >= 0 && !AGY_LIST.test(lines[end])) end--;
  end--;
  while (end >= 0 && !bare(lines[end])) end--;
  let first = end;
  while (first > 0 && bare(lines[first - 1]) && !RULE.test(lines[first - 1])) first--;
  if (end < 0) return null;
  const rows = lines.slice(first, end + 1);
  const at = rows.findIndex((l) => /^\s*>\s/.test(l));
  if (at < 0 || rows.length < 2 || rows.length > 12 || rows.some((l) => OPTION.test(l))) return null;
  const move = (n: number) => (n < at ? "\x1b[A" : "\x1b[B").repeat(Math.abs(n - at));
  const options = rows.map((l, n) => ({ n: String(n + 1), label: bare(l).replace(/^>\s+/, ""), description: "", current: n === at, checked: null, keys: `${move(n)}\r` }));
  return { ...questionAbove(lines, first), options };
}

/** The open menu on `lines` (the screen, top to bottom), or null. `agy`: Antigravity's screen. */
export function readMenu(lines: string[], agy = false): ScreenMenu | null {
  let found: MenuOption[] = [];
  let first = -1;
  /** Column of the last option's label: what's under it at least this far in belongs to it. */
  let column = Infinity;
  lines.forEach((line, y) => {
    const m = OPTION.exec(line);
    // A "1." starts a new list (only the last one on screen counts); others go on with the open one.
    if (m && (m[2] === "1" || Number(m[2]) === found.length + 1)) {
      if (m[2] === "1") { found = []; first = y; }
      const box = BOX.exec(m[3]);
      found.push({ n: m[2], label: box ? m[3].slice(box[0].length) : m[3], description: "", current: !!m[1], checked: box ? !!box[1] : null });
      column = line.search(/\d{1,2}[.)]\s/) + m[2].length + 2;
      return;
    }
    if (!found.length) return;
    // a prompt further down: what was above is the chat's text, not an open menu
    if (!m && PROMPT.test(line)) { found = []; return; }
    const text = bare(line);
    if (!text || RULE.test(line) || DASHES.test(line) || HINT.test(text)) { column = Infinity; return; }
    if (indent(line) >= column) {
      const o = found[found.length - 1];
      o.description = o.description ? `${o.description} ${text}` : text;
    }
  });
  // Only a menu with the selection marker, not a numbered list in the agent's answer.
  if (found.length < 2 || !found.some((o) => o.current)) return agy ? readList(lines) : null;
  const menu: ScreenMenu = { ...questionAbove(lines, first), options: found };
  if (agy) {
    const under = lines.slice(first).map(bare);
    if (under.some((l) => /\benter Submit\b/.test(l))) menu.submit = "\r";
    if (under.some((l) => l.startsWith("Your answer:"))) menu.writing = true;
  }
  return menu;
}

/** The row of the program's message box, when it's open: what's typed goes there, not into a menu.
 *  It has a line right above it (an earlier message in the chat hasn't), and no selected option under
 *  it. An option past the first right under a line is a menu's too, one whose top is cut off. -1: none. */
export function promptRow(lines: string[]): number {
  let row = -1;
  lines.forEach((line, y) => {
    const option = OPTION.exec(line);
    if (option?.[1] && !(option[2] === "1" && y > 0 && RULE.test(lines[y - 1]))) row = -1;
    else if (PROMPT.test(line) && y > 0 && RULE.test(lines[y - 1])) row = y;
  });
  return row;
}

/** The program's message box is open ([`promptRow`]). */
export const hasPrompt = (lines: string[]) => promptRow(lines) >= 0;

/** An option is selected on the screen, whether or not its menu could be read (its top may be cut off). */
export const hasSelection = (lines: string[]) => lines.some((l) => !!OPTION.exec(l)?.[1]);

/** The same menu on screen (whatever is selected or ticked in it). */
export const sameMenu = (a: ScreenMenu | null, b: ScreenMenu | null) =>
  !!a && !!b && a.question === b.question && a.options.map((o) => o.label).join("\n") === b.options.map((o) => o.label).join("\n");

/** Whether the selected option takes text ("Type something", "No, and tell Claude what to do"). */
export const takesText = (m: ScreenMenu) => !!m.writing || m.options.some((o) => o.current && /^type (something|your|here)\b|\btell claude\b/i.test(o.label));
