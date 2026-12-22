// `@path` and `!command` in the DevCat Agent's chat box. No Tauri here: checked by `pnpm check:agent`.

/** Whether what comes after `before` is inside code: a fenced block, or `…` on its own line. */
function inCode(before: string): boolean {
  const lines = before.split("\n");
  let fence = "";
  for (const l of lines.slice(0, -1)) {
    const mark = /^\s{0,3}(`{3,}|~{3,})/.exec(l)?.[1];
    if (!mark) continue;
    if (!fence) fence = mark;
    else if (mark[0] === fence[0] && mark.length >= fence.length) fence = "";
  }
  return !!fence || (lines[lines.length - 1].split("`").length - 1) % 2 === 1;
}

/** An `@` starts a name after nothing, a space or an opening bracket or quote: not in a word (an email). */
const STARTS = /(^|[\s([{"'“‘])@("[^"\n]*"?|[^\s"]*)/g;

/** The mention being written at `caret`: where its `@` is, and what's typed after it. */
export function mentionAt(text: string, caret: number): { start: number; query: string } | null {
  const before = text.slice(0, caret);
  for (const m of before.matchAll(STARTS)) {
    const start = m.index + m[1].length;
    // (a name with spaces is quoted, and over at its second quote)
    if (m.index + m[0].length !== caret || (m[2].length > 1 && m[2].startsWith("\"") && m[2].endsWith("\""))) continue;
    if (inCode(text.slice(0, start))) return null;
    return { start, query: m[2].replace(/^"/, "") };
  }
  return null;
}

/** How a path is written in a message. */
export const mention = (path: string) => (/[\s"]/.test(path) ? `@"${path}"` : `@${path}`);

/** The paths a message mentions. `known` says whether a name is a file or folder there: a name with a
 *  full stop or a bracket after it is the one without, when only that is known. */
export function mentionsIn(text: string, known: (path: string) => boolean): string[] {
  const out: string[] = [];
  for (const m of text.matchAll(STARTS)) {
    if (inCode(text.slice(0, m.index + m[1].length))) continue;
    const quoted = m[2].startsWith("\"");
    const name = quoted ? m[2].slice(1).replace(/"$/, "") : m[2];
    const bare = name.replace(/[.,;:!?)\]}'’”]+$/, "");
    const path = [name, bare].map((n) => n.replace(/^\.\//, "")).find((n) => n && (known(n) || known(`${n}/`)));
    if (path && !out.includes(path)) out.push(path);
  }
  return out;
}

/** Every name `text` has after an `@`, as `mentionsIn` may take it: with and without what follows it. */
export function namedIn(text: string): Set<string> {
  const out = new Set<string>();
  mentionsIn(text, (p) => { out.add(p.replace(/\/$/, "")); return false; });
  return out;
}

/** `known` for `mentionsIn`, leaving `names` (from `namedIn`) out. */
export const without = (names: Set<string>, known: (path: string) => boolean) => (path: string) => !names.has(path.replace(/\/$/, "")) && known(path);

/** A message put back in the chat box, which mustn't become a command there (it may be a phone's). */
export const asText = (text: string) => (shellCommand(text) === null ? text : ` ${text}`);

/** The command of a message that starts with `!` (empty while there's only the `!`), else null. A
 *  Markdown picture (`![…](…)`) is text. */
export function shellCommand(text: string): string | null {
  return text.startsWith("!") && !/^!\[[^\]\n]*\]\(/.test(text) ? text.slice(1).trim() : null;
}
