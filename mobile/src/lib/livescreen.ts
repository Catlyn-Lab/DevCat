// What Claude Code's screen says while it works: its status line ("✶ Fermenting… (11s · ↓ 121
// tokens)") and the newest lines above it. The phone's chat shows them under its messages, which
// come from the transcript only once they're complete.
// No runtime imports but screenmenu.ts: `pnpm mobile:check-live` runs livescreen.check.ts with plain node.
import type { Item } from "../../../src/features/agent/model";
import { promptRow, readMenu } from "./screenmenu.ts";

export interface LiveScreen {
  /** Without its spinner. */
  status: string;
  /** The turn's lines above it, oldest first; [`newLines`] leaves out what the chat shows. */
  lines: string[];
}

/** A status line starts in the first column with a spinner's frame; text of an answer is indented. */
const SPINNER = /^[·✢✳✶✻✽∗*]\s+(?=\S)/;
/** A finished turn's line ("✻ Cooked for 43s · done 7:30 PM"). */
const DONE = /\sfor \d+[hms]\b|·\s*done\b/;
/** The user's message in the chat above. */
const SAID = /^[❯›>](\s|$)/;
/** Keys to press, tips, and the modes under the box. */
const HINTS = /\b(esc|enter|tab|shift\+tab|ctrl[+-]\S+( \S+)?) to\b|^\? for shortcuts|^[⏵⏸]|^Tip:/i;
/** Claude Code's own summaries of steps: the chat folds those itself. */
const SUMMARY = /^(Running|Ran|Reading|Read|Searching|Searched|Listing|Listed|Writing|Wrote|Editing|Edited)\b.*\b\d+ (shell commands?|files?|patterns?|director(y|ies)|lines?)\b|^(Running|Waiting)…|^(Added|Removed) \d+ lines?\b/;
/** Rules, boxes, tables and the blocks of its banner. */
const DRAWN = /[\u2500-\u259f]/;

/** The status and lines of a working Claude Code on `screen` (top to bottom), or null when it can't
 *  be read: no message box (something else is asked), a menu, or no status line. */
export function readLive(screen: string[]): LiveScreen | null {
  const box = promptRow(screen);
  if (box < 1 || readMenu(screen)) return null;
  // above the box's line: only indented lines (tasks, tips) may be under the status line
  const above = screen.slice(0, box - 1);
  let at = above.length - 1;
  while (at >= 0 && (!above[at].trim() || /^\s/.test(above[at]))) at--;
  if (at < 0 || !SPINNER.test(above[at]) || DONE.test(above[at])) return null;
  let status = above[at].replace(SPINNER, "").trim();
  // on a narrow screen it goes on in indented lines
  const open = () => !status.includes("…") || status.split("(").length > status.split(")").length;
  for (let y = at + 1; y <= at + 2 && open() && /^\s+\S/.test(above[y] ?? ""); y++) status += ` ${above[y].trim()}`;
  if (!status.includes("…")) return null;
  status = status.replace(/\s*·\s*(esc|ctrl\+\S+) to [^·)]*/g, "").replace(/\s*\((esc|ctrl\+\S+) to [^)]*\)/g, "").trim();

  // this turn's part of what's above: after the user's message (and its further lines) or the last
  // turn's end
  let from = 0;
  for (let y = 0; y < at; y++) {
    if (SAID.test(above[y])) {
      while (y + 1 < at && /^\s+\S/.test(above[y + 1]) && !above[y + 1].includes("⎿")) y++;
      from = y + 1;
    } else if (SPINNER.test(above[y])) from = y + 1;
  }
  const lines = above.slice(from, at)
    .map((l) => l.replace(/^[\s⏺●⎿]+|\s+$/g, ""))
    .filter((l) => /[\p{L}\p{N}]/u.test(l) && !DRAWN.test(l) && !HINTS.test(l) && !SUMMARY.test(l));
  return { status, lines: lines.slice(-24) };
}

const plain = (t: string) => t.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "");

/** A screen line without what Claude Code puts around the text itself. */
function inner(line: string): string {
  const t = line
    .replace(/\s*\((\d+[hms][^)]*|\d+ lines?)\)$/, "") // "(15s · 4 lines)"
    .replace(/\s*·\s*(\d+[hms]\s*)+…?$/, "") // "· 23s"
    .replace(/^\$\s+/, "") // a command
    .replace(/^\d+\s+([+-]\s+|\s)/, ""); // a diff's line number
  // "Bash(npm test)", "Read(src/a.ts)"
  return /^[A-Z]\w*\((.*?)\)?…?$/.exec(t)?.[1] ?? t;
}

/** The newest `max` of `lines` that aren't in `shown` (what the chat shows). */
export function newLines(lines: string[], shown: string[], max = 4): string[] {
  const said = shown.map(plain).join(" ");
  return lines.filter((l) => {
    const t = plain(inner(l));
    return !!t && !said.includes(t);
  }).slice(-max);
}

/** The texts of the chat's last items: its messages, and what its steps were given. */
export function shownText(items: Item[]): string[] {
  const out: string[] = [];
  const add = (v: unknown) => {
    if (typeof v === "string") out.push(v);
    else if (v && typeof v === "object") Object.values(v).forEach(add);
  };
  for (const i of items.slice(-12)) {
    if (i.kind === "answer" || i.kind === "user") out.push(i.text);
    else if (i.kind === "tool") add(i.input);
  }
  return out;
}
