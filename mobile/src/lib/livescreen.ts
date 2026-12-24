// What Claude Code's screen says while it works: its status line ("✶ Fermenting… (11s · ↓ 121
// tokens)") and the newest lines above it. The phone's chat shows them under its messages, which
// come from the transcript only once they're complete.
// No runtime imports but screenmenu.ts: `pnpm mobile:check-live` runs livescreen.check.ts with plain node.
import type { Item } from "../../../src/features/agent/model";
import { promptRow, readMenu } from "./screenmenu.ts";

export interface LiveScreen {
  /** Without its spinner. Empty while it writes an answer: it has no status line then. */
  status: string;
  /** The turn's lines above it, oldest first, the first of a block marked [`BLOCK`]; [`newLines`]
   *  leaves out what the chat shows. */
  lines: string[];
}

/** Claude Code's dot before an answer or a step, kept: a short answer of its own is told by it. */
const BLOCK = "⏺ ";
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
/** The end of a step's "(7s · 1 line)" that went on to a line of its own. */
const COUNT = /^\d+ lines?\)$/;
const INDENTED = /^\s+\S/;
/** Under a message typed while Claude Code works, until it reads it. */
const QUEUED = /^\s+⎿\s+Queued( ·|$)/;
/** A turn stopped with Esc ends with this, not with a finished turn's line. */
const STOPPED = /^\s+⎿\s+Interrupted · What should/;

/** The last row of what goes on in indented lines under row `y`. */
function wrapped(rows: string[], y: number): number {
  while (INDENTED.test(rows[y + 1] ?? "") && !rows[y + 1].includes("⎿")) y++;
  return y;
}

/** Messages typed while Claude Code works sit above its status line, and only the last one says
 *  "Queued": the row where those that start at row `y` end, or -1 when none are queued there. */
function queuedEnd(rows: string[], y: number): number {
  for (let z = y + 1; z < rows.length; z++) {
    const l = rows[z];
    if (QUEUED.test(l)) return wrapped(rows, z);
    // an answer or a step's result: the message at `y` was read before these
    if (l.trim() && !SAID.test(l) && (!INDENTED.test(l) || l.includes("⎿"))) return -1;
  }
  return -1;
}

/** The status and lines of a working Claude Code on `screen` (top to bottom), or null when it can't
 *  be read: no message box (something else is asked), a menu, or neither a status line nor an answer
 *  at the end. An answer at the end may be a finished one: show it only while Claude Code works. */
export function readLive(screen: string[]): LiveScreen | null {
  const box = promptRow(screen);
  if (box < 1 || readMenu(screen)) return null;
  // above the box's line: only indented lines (tasks, tips) may be under the status line
  const above = screen.slice(0, box - 1);
  let at = above.length - 1;
  while (at >= 0 && (!above[at].trim() || /^\s/.test(above[at]))) at--;
  if (at >= 0 && SAID.test(above[at])) {
    // messages typed while it writes sit under its text
    let first = at;
    for (let y = at; y >= 0 && (SAID.test(above[y]) || !above[y].trim() || INDENTED.test(above[y])); y--) if (SAID.test(above[y])) first = y;
    if (queuedEnd(above, first) < 0) return null;
    return writes(above.slice(0, first));
  }
  // (a long answer's first line may be off the screen; the row right above the box is a notice's)
  if (at < 0 || /^[⏺●]/.test(above[at])) return writes(above.slice(0, -1));
  if (!SPINNER.test(above[at]) || DONE.test(above[at])) return null;
  let status = above[at].replace(SPINNER, "").trim();
  // on a narrow screen it goes on in indented lines
  const open = () => !status.includes("…") || status.split("(").length > status.split(")").length;
  for (let y = at + 1; y <= at + 2 && open() && /^\s+\S/.test(above[y] ?? ""); y++) status += ` ${above[y].trim()}`;
  if (!status.includes("…")) return null;
  status = status.replace(/\s*·\s*(esc|ctrl\+\S+) to [^·)]*/g, "").replace(/\s*\((esc|ctrl\+\S+) to [^)]*\)/g, "").trim();

  return { status, lines: turnLines(above.slice(0, at)) };
}

/** Claude Code writes an answer: `rows` end with it. */
function writes(rows: string[]): LiveScreen | null {
  const lines = turnLines(rows);
  // (a turn stopped with Esc ends with this question)
  return lines.length && !/What should Claude do instead/.test(lines[lines.length - 1]) ? { status: "", lines } : null;
}

/** This turn's part of `rows`: after the user's message or the last turn's end. A queued message
 *  doesn't start a turn: it's left out, and the lines above it stay. */
function turnLines(rows: string[]): string[] {
  let turn: string[] = [];
  for (let y = 0; y < rows.length; y++) {
    if (SAID.test(rows[y])) {
      const queued = queuedEnd(rows, y);
      if (queued >= 0) y = queued;
      else { y = wrapped(rows, y); turn = []; }
    } else if (SPINNER.test(rows[y]) || STOPPED.test(rows[y])) {
      y = wrapped(rows, y);
      turn = [];
    } else turn.push(rows[y]);
  }
  const lines = turn.flatMap((l) => {
    const text = l.replace(/^[\s⏺●⎿]+|\s+$/g, "");
    if (!/[\p{L}\p{N}]/u.test(text) || DRAWN.test(text) || HINTS.test(text) || SUMMARY.test(text) || COUNT.test(text)) return [];
    return [/^[⏺●]/.test(l) ? BLOCK + text : text];
  });
  return lines.slice(-24);
}

/** `&amp;` and its like, escaped once or more: a terminal shows another form of them than was written. */
const ENTITY = /&(?:amp;)*(?:amp|lt|gt|quot|apos|nbsp|#\d+);/gi;
/** Only letters and figures, to compare the screen's text with the transcript's. */
const plain = (t: string) => t.replace(ENTITY, "").toLowerCase().replace(/[^\p{L}\p{N}]+/gu, "");

/** A screen line without what Claude Code puts around the text itself. */
function inner(line: string): string {
  const t = line
    .replace(/\s*\((\d+[hms][^)]*|\d+ lines?)\)$/, "") // "(15s · 4 lines)"
    .replace(/\s*\((\d+[hms]\s*)+·$/, "") // "(7s ·", the rest on the next line
    .replace(/\s*·\s*(\d+[hms]\s*)+…?$/, "") // "· 23s"
    .replace(/^\$\s+/, "") // a command
    .replace(/^\d+\s+([+-]\s+|\s)/, ""); // a diff's line number
  // "Bash(npm test)", "Read(src/a.ts)"
  return /^[A-Z]\w*\((.*?)\)?…?$/.exec(t)?.[1] ?? t;
}

/** A list's marker as the screen draws it: it letters nested ones ("a.", "i.") and counts "1." "1." on. */
const SCREEN_MARK = /^([-*+•]|\d{1,9}[.)]|[a-z]{1,2}\.|[ivxl]{1,6}\.)\s+/;
/** A list's marker as Markdown writes it, also in a quote. */
const WRITTEN_MARK = /^\s*(>\s*)*([-*+]|\d{1,9}[.)])\s+/;
/** A link in Markdown: the screen may show its words without its address. */
const LINK = /!?\[((?:[^[\]]|\[[^[\]]*\])*)\]\((?:[^()]|\([^()]*\))*\)/g;
/** The row of dashes under a table's header. */
const TABLE_RULE = /^\s*\|?\s*:?-+:?\s*(\|\s*:?-+:?\s*)*\|?\s*$/;

/** A screen line ready to be compared: as it is, and without a list's marker. */
function screenForms(line: string): string[] {
  const t = inner(line);
  return [...new Set([plain(t), plain(t.replace(SCREEN_MARK, ""))])].filter(Boolean);
}

/** An answer's Markdown roughly as the screen shows it: without its tables (drawn with boxes, which
 *  [`readLive`] leaves out: the lines around one then follow each other), its lists' markers and its
 *  links' addresses. */
function asShown(markdown: string): string {
  const rows = markdown.split("\n");
  const out: string[] = [];
  for (let n = 0; n < rows.length; n++) {
    if (rows[n].includes("-") && rows[n].includes("|") && TABLE_RULE.test(rows[n])) {
      out.pop(); // its header
      while (rows[n + 1]?.includes("|")) n++;
    } else out.push(rows[n].replace(WRITTEN_MARK, "").replace(LINK, "$1"));
  }
  return out.join("\n");
}

/** A step's command ("$ make", "Bash(make)") and a diff's numbered line, by their shape. */
const COMMAND = /^(\$ |[A-Z]\w*\()/;
const DIFF = /^\d+\s+([+-]\s|\s)/;
/** Fewer letters and figures than this mean nothing by themselves: "ok" is in any message. */
const LONG = 12;
/** The end of an answer that's this short says nothing about which answer it is. */
const END = 4;

/** What the chat shows, ready to compare screen lines with ([`shownText`]). */
export interface Shown {
  /** Its messages and what its steps were given, only letters and figures. */
  said: string;
  /** Each answer as a whole: as written, and as the screen shows it. */
  answers: Set<string>;
  /** Each thing a step was given as a whole, and the ends of a path. */
  given: Set<string>;
}

/** Whether a block of the screen is an answer the chat has, as a whole: its first line starts one,
 *  and its last line ends that one, or another block follows. What's between may look unlike what was
 *  written (a table drawn as lines of its own). A new answer that starts as an older one did is still
 *  being written: it's last on the screen, and doesn't end as that one. */
function wholeAnswer(first: string[], end: string[], followed: boolean, answers: Set<string>): boolean {
  for (const a of answers) {
    if (first.some((t) => a.startsWith(t) && (t.length >= LONG || a === t)) && (followed || end.some((t) => t.length >= END && a.endsWith(t)))) return true;
  }
  return false;
}

/** The newest `max` of the lines after the last one the chat has: what's above that one is as old. */
export function newLines(lines: string[], shown: Shown, max = 4): string[] {
  let last = -1;
  let above: string[] = [];
  let had = false;
  /** The first line of the block that's being read (none for a step's command). */
  let first: string[] = [];
  const out: string[] = [];
  /** The block that was being read is over. */
  const close = (followed: boolean) => {
    if (first.length && wholeAnswer(first, above, followed, shown.answers)) last = out.length - 1;
  };
  for (const line of lines) {
    const block = line.startsWith(BLOCK);
    const body = block ? line.slice(BLOCK.length) : line;
    const forms = screenForms(body);
    if (!forms.length) continue;
    if (block) {
      close(true);
      first = COMMAND.test(body) ? [] : forms;
    }
    had = forms.some((t) => (t.length >= LONG && shown.said.includes(t))
      // a short one only as a whole: an answer of its own, or a step's command
      || (block && shown.answers.has(t))
      || (COMMAND.test(body) && shown.given.has(t))
      // or going on from the line above: a wrapped message or command, a diff's next line
      || (had && (above.some((a) => shown.said.includes(a + t)) || (DIFF.test(body) && shown.said.includes(t)))));
    above = forms;
    if (had) last = out.length;
    out.push(body);
  }
  close(false);
  return out.slice(last + 1).slice(-max);
}

/** The most that's compared of one thing a step was given (a whole file, for a write): its start
 *  and its end, which the screen shows. */
const GIVEN = 2000;

/** The messages of the turn that runs and what its steps were given. */
export function shownText(items: Item[]): Shown {
  // from the last message that got an answer or a step: one sent since started no turn on the screen
  let from = items.length - 1;
  for (let answered = false; from > 0; from--) {
    const i = items[from];
    if (i.kind === "answer" || i.kind === "tool") answered = true;
    else if (i.kind === "user" && !i.during && answered) break;
  }
  const said: string[] = [];
  const answers = new Set<string>();
  const given = new Set<string>();
  const add = (v: unknown) => {
    if (typeof v === "string") {
      const text = v.length > 2 * GIVEN ? `${v.slice(0, GIVEN)}\n${v.slice(-GIVEN)}` : v;
      said.push(plain(text));
      given.add(plain(text));
      // the screen names a file from the project's folder
      if (text.length < 1000 && /^\S*\/\S*$/.test(text)) text.split("/").forEach((_, n, parts) => given.add(plain(parts.slice(n).join("/"))));
    } else if (v && typeof v === "object") Object.values(v).forEach(add);
  };
  for (const i of items.slice(Math.max(0, from))) {
    if (i.kind === "tool") add(i.input);
    else if (i.kind === "answer" || i.kind === "user") {
      // Markdown's fences aren't on the screen
      const text = i.text.replace(/^\s*```.*$/gm, "");
      const forms = i.kind === "answer" ? [plain(text), plain(asShown(text))] : [plain(text)];
      said.push(...forms);
      if (i.kind === "answer") forms.forEach((t) => answers.add(t));
    }
  }
  return { said: said.join(" "), answers, given };
}

/** Whether Claude Code works in a terminal, by the status its hooks report and what's on its screen.
 *  A permission allowed at the computer leaves it "waiting" until the step is done: then a status
 *  line says it goes on, never while a menu asks. `answered`: allowed from this phone. */
export function terminalWorks(status: string | undefined, answered: boolean, menu: boolean, statusLine: boolean): boolean {
  return status === "working" || (status === "waiting" && (answered || (statusLine && !menu)));
}
