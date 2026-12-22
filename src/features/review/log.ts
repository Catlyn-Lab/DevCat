// The Console · Network drawer's data (pure: log.check.ts runs it in node).
import type { ReviewLogEntry, ReviewLogPart, ReviewRequest } from "../../lib/types";

export interface PageLog { console: ReviewLogEntry[]; network: ReviewRequest[]; last: number }
export const EMPTY: PageLog = { console: [], network: [], last: 0 };
/** As many as DevCat keeps (telemetry.rs). */
const MAX_CONSOLE = 500, MAX_NETWORK = 300;

/** `part` (what is newer than `log.last`) added; entries it already has aren't added twice. */
export function merge(log: PageLog, part: Pick<ReviewLogPart, "console" | "network" | "last">): PageLog {
  const fresh = <T extends { id: number }>(have: T[], more: T[], max: number) => {
    const after = have.length ? have[have.length - 1].id : 0;
    const add = more.filter((e) => e.id > after);
    return add.length ? [...have, ...add].slice(-max) : have;
  };
  return {
    console: fresh(log.console, part.console, MAX_CONSOLE),
    network: fresh(log.network, part.network, MAX_NETWORK),
    last: Math.max(log.last, part.last),
  };
}

export type Level = "all" | "warn" | "error";

export function shownConsole(list: ReviewLogEntry[], level: Level, find: string): ReviewLogEntry[] {
  const f = find.trim().toLowerCase();
  return list.filter((e) =>
    (level === "all" || e.level === "error" || (level === "warn" && e.level === "warn"))
    && (!f || e.text.toLowerCase().includes(f) || !!e.at?.toLowerCase().includes(f)));
}

export function shownNetwork(list: ReviewRequest[], failed: boolean, find: string): ReviewRequest[] {
  const f = find.trim().toLowerCase();
  return list.filter((r) => (!failed || r.failed) && (!f || r.url.toLowerCase().includes(f) || r.method.toLowerCase() === f));
}

/** The end of the address, which tells requests apart; the whole one is in the tooltip. */
export function shortUrl(url: string): string {
  try {
    const u = new URL(url);
    return u.pathname === "/" && !u.search ? u.host : u.pathname + u.search;
  } catch { return url; }
}

export const statusText = (r: Pick<ReviewRequest, "status" | "error">) => (r.status ? String(r.status) : r.error ?? "?");

export function size(n: number | null): string {
  if (n === null) return "";
  return n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1048576).toFixed(1)} MB`;
}
