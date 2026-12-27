// The numbered menu a terminal program shows (Claude Code's "❯ 1. Yes  2. No …"), read from the
// lines on its screen, so the phone can show it as buttons. Antigravity's menus ("> 1. Yes…", and
// lists without numbers, answered with the arrows) are read too (`agy`), and Codex's and opencode's
// dialogs have their own reading (`menuOf`).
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
 *  hint, one of them marked. A line that doesn't start where the marked one's words do is the rest of
 *  an option, or a description: which lines are options can't be told then (null: Screen is used). */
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
  const words = /^\s*>\s+/.exec(rows[at])?.[0].length;
  if (rows.some((l, n) => n !== at && indent(l) !== words)) return null;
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

// ---------------------------------------------------------------- Codex

/** The hint under a Codex dialog. */
const CODEX_HINT = /\b(enter (to )?(confirm|continue|select|submit)|esc (to )?(cancel|skip|back|interrupt))\b/i;
/** A line of the chat above a Codex dialog: a message, a step, how long a turn took. */
const CODEX_CHAT = /^(•|›|▸|✔|✗|■|⚠)|^\s{4}▸|^\s*Worked for /;

/** Codex's numbered dialog: the same options, under a question that no line sets apart. */
function readCodexMenu(lines: string[]): ScreenMenu | null {
  const menu = readMenu(lines);
  if (!menu) return null;
  let first = lines.length - 1;
  while (first >= 0 && OPTION.exec(lines[first])?.[2] !== "1") first--;
  // (without its hint it's a numbered list the agent wrote, or one already answered)
  if (first < 0 || !lines.slice(first).some((l) => CODEX_HINT.test(l))) return null;
  let top = first - 1;
  while (top >= 0 && !RULE.test(lines[top]) && !CODEX_CHAT.test(lines[top])) top--;
  const question = lines.slice(top + 1, first).map(bare).join("\n").replace(/\n{3,}/g, "\n\n").trim();
  // a line under an option is the rest of its words, not a description
  const options = menu.options.map((o) => (o.description ? { ...o, label: `${o.label} ${o.description}`, description: "" } : o));
  return { ...menu, question, options, cut: top < 0 && !!bare(lines[0] ?? "") };
}

/** A dialog's own hint. ("esc to interrupt" is the line of a turn that runs.) */
const CODEX_ASKS = /\b(enter (to )?(confirm|continue|select|submit)|esc (to )?(cancel|skip|back))\b/i;

/** `hasSelection` for an agent of `kind`. Codex's message box has no rule over it and shows a sent
 *  "1. …" as "› 1. …", so there a dialog's hint at the bottom has to say it asks. opencode marks
 *  nothing with a sign: only its status says it asks. */
export function selectionOf(kind: string | null, lines: string[]): boolean {
  if (kind === "opencode" || !hasSelection(lines)) return false;
  return kind !== "codex" || lines.filter(bare).slice(-3).some((l) => CODEX_ASKS.test(l));
}

// ---------------------------------------------------------------- opencode

/** How a row of the screen is drawn at a column: the same text for the same background. */
export type Look = (row: number, col: number) => string;

/** A row of an opencode dialog. */
const OC_ROW = /^\s*┃/;
const OC_LIST_HINT = /\benter\s+(submit|toggle)\b.*\besc\s+dismiss\b/;
const OC_BUTTON_HINT = /⇆\s*select\s+enter\s+confirm\b/;
const OC_BUTTONS = ["Allow once", "Allow always", "Reject", "Confirm", "Cancel"];
/** A dialog is at the bottom of opencode's screen: its hint is this close to the last row. */
const OC_BOTTOM = 8;

const ocText = (l: string) => l.replace(/^\s*┃/, "").trim();

/** The row of the dialog's hint, or -1. */
function ocHint(lines: string[], hint: RegExp): number {
  let end = lines.length - 1;
  while (end >= 0 && !ocText(lines[end])) end--;
  for (let y = end; y >= 0 && y > end - OC_BOTTOM; y--) if (OC_ROW.test(lines[y]) && hint.test(lines[y])) return y;
  return -1;
}

/** The buttons side by side on a row, and the column each starts at. */
function ocButtons(line: string): { label: string; col: number }[] {
  return OC_BUTTONS.map((label) => ({ label, col: line.search(new RegExp(`(?<=\\s{2})${label}(?=\\s{2}|\\s*$)`)) })).filter((b) => b.col >= 0).sort((a, b) => a.col - b.col);
}

/** "Allow once  Allow always  Reject": which one is selected only its color says, and it's answered
 *  with the arrows and Enter. Without the colors there's nothing to offer (Screen). */
function readOpencodeButtons(lines: string[], look?: Look): ScreenMenu | null {
  const hint = ocHint(lines, OC_BUTTON_HINT);
  if (hint < 0 || !look) return null;
  let row = hint;
  while (row > hint - 4 && row >= 0 && ocButtons(lines[row]).length < 2) row--;
  const buttons = row < 0 ? [] : ocButtons(lines[row]);
  if (buttons.length < 2) return null;
  const plain = look(hint, lines[hint].search(OC_BUTTON_HINT));
  const marked = buttons.map((b, i) => (look(row, b.col) === plain ? -1 : i)).filter((i) => i >= 0);
  if (marked.length !== 1) return null;
  const [at] = marked;
  const options = buttons.map((b, i) => ({
    n: String(i + 1), label: b.label, description: "", current: i === at, checked: null,
    keys: `${(i < at ? "\x1b[D" : "\x1b[C").repeat(Math.abs(i - at))}\r`,
  }));
  let top = row - 1;
  while (top >= 0 && OC_ROW.test(lines[top]) && !lines[top].includes("△")) top--;
  const found = top >= 0 && lines[top].includes("△");
  const question = lines.slice(found ? top : top + 1, row).map((l) => ocText(l).replace(/^△\s*/, "")).filter(Boolean).join("\n");
  return { question, options, cut: !found };
}

/** opencode's questions: numbered choices (a digit picks or ticks), or the review of the answers. */
function readOpencodeList(lines: string[]): ScreenMenu | null {
  const hint = ocHint(lines, OC_LIST_HINT);
  if (hint < 0) return null;
  let top = hint;
  while (top > 0 && OC_ROW.test(lines[top - 1])) top--;
  const rows = lines.slice(top, hint).map((l) => l.replace(/^\s*┃/, ""));
  const options: MenuOption[] = [];
  let first = -1;
  rows.forEach((l, y) => {
    const m = /^\s*(\d{1,2})\.\s+(.+?)\s*$/.exec(l);
    if (m && Number(m[1]) === (m[1] === "1" ? 1 : options.length + 1)) {
      if (m[1] === "1") { options.length = 0; first = y; }
      const box = BOX.exec(m[2]);
      options.push({ n: m[1], label: box ? m[2].slice(box[0].length) : m[2], description: "", current: false, checked: box ? !!box[1] : null });
    } else if (options.length && l.trim()) {
      const o = options[options.length - 1];
      o.description = o.description ? `${o.description} ${l.trim()}` : l.trim();
    }
  });
  // the tabs of several questions ("Fruits   Confirm") aren't part of one
  const asked = (end: number) => rows.slice(0, end).map((l) => l.trim()).filter((t) => t && !/\s{2,}Confirm$/.test(t)).join("\n");
  if (!options.length) {
    if (!rows.some((l) => l.trim() === "Review")) return null;
    const answer = (n: string, label: string, keys: string) => ({ n, label, keys, description: "", current: false, checked: null });
    return { question: asked(rows.length), options: [answer("1", "Submit answers", "\r"), answer("2", "Dismiss", "\x1b")], cut: false };
  }
  // its own answer is being typed: what's under it is what was typed so far
  const writing = options.some((o) => /^type your own/i.test(o.label) && !!o.description && o.checked !== true);
  return { question: asked(first), options, cut: false, ...(writing ? { writing } : {}) };
}

// ----------------------------------------------------------------

/** The menu open on the screen of an agent of `kind` (`agentkind.ts`), or null. */
export function menuOf(kind: string | null, lines: string[], look?: Look): ScreenMenu | null {
  if (kind === "codex") return readCodexMenu(lines);
  if (kind === "opencode") return readOpencodeButtons(lines, look) ?? readOpencodeList(lines);
  return readMenu(lines, kind === "antigravity");
}
