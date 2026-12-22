// Statement splitting for "run statement under cursor". Works on raw text offsets.
import type { ConnectionKind } from "../../lib/types";

export interface StmtSpan { start: number; end: number; text: string }

/**
 * Split SQL into statements on `;`, honoring quotes, comments and Postgres
 * dollar-quoting. MSSQL also splits on lines that are just `GO`.
 */
export function splitSql(src: string, kind: ConnectionKind): StmtSpan[] {
  const out: StmtSpan[] = [];
  let start = 0;
  let i = 0;
  const n = src.length;
  const push = (end: number) => {
    const raw = src.slice(start, end);
    const lead = raw.length - raw.trimStart().length;
    const text = raw.trim();
    if (text && !isOnlyComments(text)) out.push({ start: start + lead, end: start + lead + text.length, text });
  };
  while (i < n) {
    const ch = src[i];
    const next = src[i + 1];
    if (ch === "-" && next === "-") { i = lineEnd(src, i); continue; }
    if (ch === "#" && kind === "mysql") { i = lineEnd(src, i); continue; }
    if (ch === "/" && next === "*") { i = commentEnd(src, i, kind); continue; }
    if (ch === "'" || ch === '"' || ch === "`") { i = skipQuoted(src, i, ch, kind === "mysql"); continue; }
    if (ch === "[" && kind === "mssql") { const j = src.indexOf("]", i + 1); i = j < 0 ? n : j + 1; continue; }
    if (ch === "$" && kind === "postgres") {
      const m = /^\$[A-Za-z_]*\$/.exec(src.slice(i, i + 64));
      if (m) { const j = src.indexOf(m[0], i + m[0].length); i = j < 0 ? n : j + m[0].length; continue; }
    }
    if (ch === ";") { push(i); start = i + 1; i++; continue; }
    if (kind === "mssql" && (i === 0 || src[i - 1] === "\n")) {
      const m = /^[ \t]*GO[ \t]*(\r?\n|$)/i.exec(src.slice(i, i + 16));
      if (m) { push(i); start = i + m[0].length; i += m[0].length; continue; }
    }
    i++;
  }
  push(n);
  return out;
}

/** Mongo: statements separated by blank lines or `;`. Redis: one command per line. */
export function splitScript(src: string, kind: ConnectionKind): StmtSpan[] {
  if (kind === "redis") return splitBy(src, /\r?\n/g);
  if (kind === "mongodb") return splitBy(src, /;\s*\n|\n[ \t]*\r?\n/g);
  return splitSql(src, kind);
}

function splitBy(src: string, re: RegExp): StmtSpan[] {
  const out: StmtSpan[] = [];
  let start = 0;
  const add = (end: number) => {
    const raw = src.slice(start, end);
    const lead = raw.length - raw.trimStart().length;
    const text = raw.trim().replace(/;$/, "").trim();
    if (text && !text.startsWith("//") && !text.startsWith("#")) out.push({ start: start + lead, end: start + lead + text.length, text });
  };
  for (const m of src.matchAll(re)) { add(m.index!); start = m.index! + m[0].length; }
  add(src.length);
  return out;
}

/** Statement containing `offset`, or the closest one before it (cursor after `;`). */
export function statementAt(spans: StmtSpan[], offset: number): StmtSpan | null {
  if (!spans.length) return null;
  let best: StmtSpan | null = null;
  for (const s of spans) {
    if (offset >= s.start && offset <= s.end + 1) return s;
    if (s.end < offset) best = s;
  }
  return best ?? spans[0];
}

/** `sql` with its comments gone and its quoted text emptied, so that words are looked for in the
 *  code only. MySQL runs what is in `/*!…*\/`, so that stays. */
export function stripSql(sql: string, kind: ConnectionKind): string {
  let out = "";
  let i = 0;
  const n = sql.length;
  while (i < n) {
    const ch = sql[i];
    const next = sql[i + 1];
    if ((ch === "-" && next === "-") || (ch === "#" && kind === "mysql")) { i = lineEnd(sql, i); out += "\n"; continue; }
    if (ch === "/" && next === "*") {
      const end = commentEnd(sql, i, kind);
      out += kind === "mysql" && sql[i + 2] === "!" ? ` ${sql.slice(i + 3, sql.endsWith("*/", end) ? end - 2 : end).replace(/^\d+/, "")} ` : " ";
      i = end;
      continue;
    }
    if (ch === "'" || ch === '"' || ch === "`") { i = skipQuoted(sql, i, ch, kind === "mysql"); out += ch + ch; continue; }
    if (ch === "[" && kind === "mssql") { const j = sql.indexOf("]", i + 1); i = j < 0 ? n : j + 1; out += "[]"; continue; }
    if (ch === "$" && kind === "postgres") {
      const m = /^\$[A-Za-z_]*\$/.exec(sql.slice(i, i + 64));
      if (m) { const j = sql.indexOf(m[0], i + m[0].length); i = j < 0 ? n : j + m[0].length; out += "''"; continue; }
    }
    out += ch;
    i++;
  }
  return out.trim();
}

/** A statement that changes data or the schema (a read-only connection blocks it). */
export function isWrite(sql: string, kind: ConnectionKind): boolean {
  return /^(insert|update|delete|drop|truncate|alter|create|replace|merge|grant|revoke|rename)\b/i.test(stripSql(sql, kind));
}

/** A statement to confirm on production: it drops, or deletes or updates every row. */
export function isRisky(sql: string, kind: ConnectionKind): boolean {
  const s = stripSql(sql, kind);
  return /^(drop|truncate)\b/i.test(s) ||
    (/^(delete|update)\b/i.test(s) && !/\bwhere\b/i.test(s)) ||
    /^alter\b[\s\S]*\bdrop\b/i.test(s);
}

function lineEnd(s: string, i: number) {
  const j = s.indexOf("\n", i);
  return j < 0 ? s.length : j + 1;
}

/** Where the block comment that opens at `i` ends. Postgres and SQL Server nest them: a `WHERE`
 *  after an inner `*\/` is still in the comment. */
function commentEnd(s: string, i: number, kind: ConnectionKind) {
  const nests = kind === "postgres" || kind === "mssql";
  let depth = 1;
  for (let j = i + 2; j < s.length; j++) {
    if (s[j] === "*" && s[j + 1] === "/") {
      if (--depth === 0) return j + 2;
      j++;
    } else if (nests && s[j] === "/" && s[j + 1] === "*") {
      depth++;
      j++;
    }
  }
  return s.length;
}

function skipQuoted(s: string, i: number, q: string, backslash: boolean) {
  let j = i + 1;
  while (j < s.length) {
    if (backslash && s[j] === "\\") { j += 2; continue; }
    if (s[j] === q) {
      if (s[j + 1] === q) { j += 2; continue; }
      return j + 1;
    }
    j++;
  }
  return s.length;
}

function isOnlyComments(t: string) {
  return t.replace(/--[^\n]*|\/\*[\s\S]*?\*\//g, "").trim() === "";
}
