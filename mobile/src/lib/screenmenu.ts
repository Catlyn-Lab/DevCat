// The numbered menu a terminal program shows (Claude Code's "❯ 1. Yes  2. No …"), read from the
// lines on its screen, so the phone can show it as buttons.
// No runtime imports: `pnpm mobile:check-menu` runs screenmenu.check.ts with plain node.

export interface MenuOption {
  /** What to press. */
  n: string;
  label: string;
  /** The lines under the label. */
  description: string;
  /** The program has this one selected. */
  current: boolean;
  /** A checkbox (several can be picked), and whether it's ticked; null = a plain option. */
  checked: boolean | null;
}
export interface ScreenMenu {
  /** What the program asks: the lines above the options. */
  question: string;
  options: MenuOption[];
}

const OPTION = /^[\s│|]*(❯|›|>)?\s*(\d{1,2})[.)]\s+(.+?)[\s│|]*$/;
const PROMPT = /^[\s│|]*[❯›>](\s|$)/;
const RULE = /^[\s╭╰├]*[─━═╌]{8,}/;
const BOX = /^\[\s*([^\]\s]?)\s*\]\s*/;
/** The hint under a menu ("Enter to select · Esc to cancel"). */
const HINT = /\b(enter to|esc to|tab to|to navigate|to cancel|to amend)\b/i;
/** The steps of several questions ("←  ☐ Auth  ✔ Submit  →"). */
const STEPS = /^←.*→$/;
const QUESTION_LINES = 14;

const bare = (l: string) => l.replace(/^[\s│|]+|[\s│|]+$/g, "");
const indent = (l: string) => l.length - l.replace(/^[\s│|]+/, "").length;

/** The open menu on `lines` (the screen, top to bottom), or null. */
export function readMenu(lines: string[]): ScreenMenu | null {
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
    if (!text || RULE.test(line) || HINT.test(text)) { column = Infinity; return; }
    if (indent(line) >= column) {
      const o = found[found.length - 1];
      o.description = o.description ? `${o.description} ${text}` : text;
    }
  });
  // Only a menu with the selection marker, not a numbered list in the agent's answer.
  if (found.length < 2 || !found.some((o) => o.current)) return null;
  const above: string[] = [];
  for (let y = first - 1; y >= 0 && above.length < QUESTION_LINES; y--) {
    if (RULE.test(lines[y])) break;
    const text = bare(lines[y]);
    if (!STEPS.test(text)) above.unshift(text);
  }
  return { question: above.join("\n").replace(/\n{3,}/g, "\n\n").trim(), options: found };
}

/** The same menu on screen (whatever is selected or ticked in it). */
export const sameMenu = (a: ScreenMenu | null, b: ScreenMenu | null) =>
  !!a && !!b && a.question === b.question && a.options.map((o) => o.label).join("\n") === b.options.map((o) => o.label).join("\n");

/** Whether the selected option takes text ("Type something", "No, and tell Claude what to do"). */
export const takesText = (m: ScreenMenu) => m.options.some((o) => o.current && /\b(tell|type)\b/i.test(o.label));
