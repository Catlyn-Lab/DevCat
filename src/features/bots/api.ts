// The user's bots (src-tauri/src/bots): agents that work by themselves in a project. They run in a
// process of their own (`devcat bots`); every call here goes through DevCat to it, or, with
// `computer`, to the bots of a paired computer (which take fewer calls: `DEVICE_READ` / `DEVICE_WRITE`).
// Events (window): "bots-event" (state / item / live), "bots-step" (a step of a task's details).
import { invoke } from "@tauri-apps/api/core";
import type { AgentJobSchedule } from "../../lib/types";

export type RuleKind = "auto" | "ask" | "never";
export interface Rule { id: string; kind: RuleKind; text: string; patterns: string[] }
export interface Account { provider: string; model: string }
export interface Hours { from: string; to: string; days: number[] }
export interface Planned { id: string; text: string; schedule: AgentJobSchedule; enabled: boolean; nextMs: number | null }
export interface TelegramSettings {
  enabled: boolean; username: string; chat: string; chatName: string; user: string;
  sendAnswers: boolean; sendQuestions: boolean; sendProblems: boolean; sendFiles: boolean;
  allowMessages: boolean; allowApprovals: boolean; instructions: string; quietFrom: string; quietTo: string;
}
export interface TelegramNow { code: string | null; asking: string | null; problem: string | null; running: boolean; hasToken: boolean }
export interface Told { name: string; role: string; instructions: string; rules: Rule[] }
export interface Change { id: string; at: number; by: string; what: string; before: Told }
export type BotStatus = "idle" | "working" | "asks" | "paused" | "queued" | "noTokens" | "elsewhere";

export interface Bot extends Told {
  id: string; admin: boolean; projectId: string; project: string; folder: string;
  accounts: Account[]; effort: string; mode: "auto" | "careful" | "readOnly"; fullAccess: boolean;
  hours: Hours; plans: Planned[]; paused: boolean; telegram: TelegramSettings;
  service: { label: string; path: string; stage: "connected" | "moved" } | null;
  history: Change[]; createdAt: number;
  // what it does now
  status: BotStatus; needs: number; queued: number; job: string | null; doing: string | null; writing: string | null;
  /** Every AI account waits for tokens: until then (ms). */
  tokensAt: number | null;
  telegramNow: TelegramNow | null;
  last: { at: number; text: string; from: string } | null;
}

export interface From { kind: "user" | "bot" | "agent" | "schedule" | "computer" | "system"; id: string; name: string; via: string; computer: string }
export interface Handover { task: string; done: string; left: string; finishedWhen: string; branch: string }
export interface Job {
  id: string; bot: string; kind: "message" | "task" | "reply" | "schedule"; title: string; text: string; from: From; handover: Handover | null;
  state: "queued" | "working" | "done" | "failed" | "stopped"; createdAt: number; startedAt: number | null; finishedAt: number | null; result: string; provider: string;
}
export type ItemKind = "text" | "say" | "file" | "approval" | "question" | "draft" | "change" | "task" | "notice" | "problem";
export interface Item {
  id: string; at: number; from: From; kind: ItemKind; text: string;
  // each kind has its own (see engine.rs)
  // eslint-disable-next-line @typescript-eslint/no-explicit-any
  data: any;
  /** "open" waits for the user; then answered, allowed, denied or expired. */
  state: "" | "open" | "answered" | "allowed" | "denied" | "expired"; job: string;
}
export type Tell = "all" | "needs" | "off";
export interface BotSettings { notify: Tell; notifyBots: Record<string, Tell>; keepAlive: boolean }
export interface BotsState {
  bots: Bot[]; jobs: Job[]; /** AI connection → no tokens until (ms). */ limits: Record<string, number>;
  settings: BotSettings; others: { computer: string; name: string; bots: unknown[]; heardAt: number; waiting: number }[];
  keptAlive: boolean; running: boolean; version: string;
}
export interface Step { at: number; kind: "start" | "text" | "tool" | "output" | "problem"; text: string }
export interface JobLog { job: Job; steps: Step[]; total: number; session: { id: string; folder: string } | null }
export interface Found { label: string; path: string; command: string; folder: string; variables: string[]; ruleFiles: string[]; running: boolean; known: boolean }
export interface Answer { decision?: "allow" | "always" | "deny"; note?: string; answers?: Record<string, string> }

export type Where = string | null | undefined;
const call = <T>(computer: Where, cmd: string, args: Record<string, unknown> = {}) => invoke<T>("bots_call", { computer: computer ?? null, cmd, args });

export const botsApi = {
  state: (c: Where) => call<BotsState>(c, "state"),
  chat: (c: Where, bot: string, before?: string, limit = 60) => call<{ items: Item[]; more: boolean }>(c, "chat", { bot, before: before ?? null, limit }),
  log: (c: Where, job: string, from = 0) => call<JobLog>(c, "log", { job, from }),
  file: (c: Where, bot: string, file: string) => call<{ data: string }>(c, "file", { bot, file }),
  /** Where a chat's file is kept on this computer. */
  filePath: (bot: string, file: string) => call<string>(null, "file_path", { bot, file }),
  attach: (bot: string, name: string, data: string) => call<string>(null, "attach", { bot, name, data }),
  send: (c: Where, bot: string, text: string, files: string[] = []) => call<void>(c, "send", { bot, text, files }),
  answer: (c: Where, bot: string, item: string, answer: Answer) => call<void>(c, "answer", { bot, item, answer }),
  stop: (c: Where, bot: string) => call<void>(c, "stop", { bot }),
  cancel: (c: Where, job: string) => call<void>(c, "cancel", { job }),
  pause: (c: Where, bot: string, paused: boolean) => (c ? call<void>(c, "pause", { bot, paused }) : call<void>(null, "set", { bot, patch: { paused } })),
  admin: (p: { projectId: string; project: string; folder: string; accounts: Account[] }) => call<Bot>(null, "admin", p),
  set: (bot: string, patch: Partial<Pick<Bot, "accounts" | "effort" | "mode" | "fullAccess" | "hours" | "plans" | "paused" | "telegram">>) => call<void>(null, "set", { bot, patch }),
  change: (bot: string, told: Told, what: string) => call<Change[]>(null, "change", { bot, told, what }),
  undo: (bot: string, change: string) => call<void>(null, "undo", { bot, change }),
  remove: (bot: string) => call<void>(null, "delete", { bot }),
  settings: (patch: Partial<BotSettings>) => call<void>(null, "settings", { patch }),
  telegramToken: (bot: string, token: string) => call<TelegramNow>(null, "telegram_token", { bot, token }),
  telegramCode: (bot: string) => call<TelegramNow>(null, "telegram_code", { bot }),
  telegramAllow: (bot: string, yes: boolean) => call<void>(null, "telegram_allow", { bot, yes }),
  telegramRemove: (bot: string) => call<void>(null, "telegram_remove", { bot }),
  find: () => call<Found[]>(null, "find"),
  connect: (f: Found, name: string, p: { projectId: string; project: string; folder: string }) => call<Bot>(null, "connect", { label: f.label, name, ...p }),
  service: (bot: string) => call<{ running: boolean; label: string; path: string; stage: string }>(null, "service", { bot }),
  servicePower: (bot: string, on: boolean) => call<void>(null, "service_power", { bot, on }),
  serviceTake: (bot: string, take: boolean) => call<void>(null, "service_take", { bot, take }),
  copyRules: (bot: string) => call<void>(null, "copy_rules", { bot }),
};
