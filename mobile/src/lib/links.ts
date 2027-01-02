// Links that open one place in DevCat Mobile: from a notification, a bot's Telegram message or a
// linked chat app (`place_link` in src-tauri/src/remote/mod.rs):
//   devcat://open?host=<computer>&kind=…&…            (the app)
//   <page>/open.html#host=…, <page>/#host=…&kind=…    (the browser version)
// They pair nothing: a place opens only on a computer this phone is paired with already.
// Checked by links.check.ts (`pnpm mobile:check-links`).
import type { Route } from "./types";

/** What to open (`integrations::Note::open` on the computer), and on which computer. */
export interface Place {
  host?: string; kind: string; sessionId?: string; cwd?: string; providerId?: string; ptyId?: string; runId?: string;
  botId?: string; /** An entry of the chat. */ item?: string; topic?: string; /** "review": among what waits for an answer. */ tab?: string;
  /** Android's own notifications number their links: the last one is handed over again after a reload. */ n?: string;
}
const KEYS = ["host", "kind", "sessionId", "cwd", "providerId", "ptyId", "runId", "botId", "item", "topic", "tab", "n"] as const;

/** The place a link names; null for any other link. */
export function parsePlace(link: string): Place | null {
  const i = link.search(/[#?]/);
  if (i < 0 || !/^(devcat:\/\/(open|chat)|https?:\/\/)/i.test(link)) return null;
  const q = new URLSearchParams(link.slice(i + 1));
  // (links of DevCat 0.46 and older: a chat)
  if (q.get("chat") && q.get("host")) return { host: q.get("host")!, kind: "chat", sessionId: q.get("chat")!, cwd: q.get("cwd") ?? "", providerId: q.get("provider") ?? "" };
  if (!q.get("host") || !q.get("kind")) return null;
  const p: Place = { kind: "" };
  for (const k of KEYS) { const v = q.get(k); if (v) p[k] = v; }
  return p;
}

/** The app's link to a place. */
export function appPlace(p: Place): string {
  return `devcat://open?${KEYS.filter((k) => p[k]).map((k) => `${k}=${encodeURIComponent(p[k]!)}`).join("&")}`;
}

/** The screens of a place, from the start; null when there's nothing to open. */
export function routesOf(o: Place): Route[] | null {
  const agents: Route[] = [{ s: "computers" }, { s: "agents" }];
  const bots: Route[] = [{ s: "computers" }, { s: "bots" }];
  if (o.kind === "chat" && o.sessionId && o.cwd && o.providerId) return [...agents, { s: "agentchat", cwd: o.cwd, providerId: o.providerId, sessionId: o.sessionId }];
  // (a Claude Code chat that waits for an answer)
  if (o.kind === "claude" && o.cwd && (o.runId || o.sessionId)) return [...agents, { s: "claudechat", cwd: o.cwd, providerId: o.providerId ?? "", sessionId: o.sessionId ?? null, runId: o.runId }];
  const tab = o.tab === "review" ? { tab: "review" as const } : {};
  if (o.kind === "bot" && o.topic) return [...bots, { s: "botroom", topic: o.topic, item: o.item, botId: o.botId, ...tab }];
  if (o.kind === "bot" && o.botId) return [...bots, { s: "botchat", botId: o.botId, item: o.item, ...tab }];
  if (o.kind === "terminal" && o.ptyId) return [...agents, { s: "terminal", id: o.ptyId }];
  return null;
}
