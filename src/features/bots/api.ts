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
/** What waits is said again on Telegram every so many minutes, between these hours. */
export interface Remind { on: boolean; minutes: number; hours: Hours }
export interface TelegramSettings {
  enabled: boolean; username: string; chat: string; chatName: string; user: string;
  sendAnswers: boolean; sendQuestions: boolean; sendProblems: boolean; sendFiles: boolean; /** Each message has a button that opens its place in DevCat Mobile. */ sendLink: boolean;
  allowMessages: boolean; allowApprovals: boolean; instructions: string; quietFrom: string; quietTo: string; /** None from DevCat 0.47 or older. */ remind?: Remind;
  /** What a phone is told instead of the chat: whether one is linked. */ linked?: boolean;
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
  /** What the agents it started work on now. None from a DevCat before them. */ agents?: string[];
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
  /** "open" waits for the user; then answered, allowed, denied, cancelled (set aside: nothing follows) or expired. */
  state: "" | "open" | "answered" | "allowed" | "denied" | "cancelled" | "expired"; job: string;
}
export interface TopicMember { id: string; name: string; computer: string }
/** A group chat of bots about one subject ("Checkout"), made by the user or the Admin. The Admin is in every one. */
export interface Topic {
  id: string; projectId: string; project: string; name: string; about?: string;
  /** False (or none, from DevCat 0.46): one that DevCat made by itself of a task, before topics were set up. */ made?: boolean; /** Its earlier names. */ was: string[];
  /** `id` is empty for a bot on another computer (`computer`: that one's name). */
  bots: TopicMember[];
  createdAt: number; at: number; /** Its tasks that go on or wait. */ jobs: string[]; needs: number;
}
export interface Said { bot: string; item: Item }
/** A card that waits for the user's answer, and the topic it was asked in. */
export interface Waiting { bot: string; topic: string | null; item: Item }
export type Tell = "all" | "needs" | "off";
export interface BotSettings { notify: Tell; notifyBots: Record<string, Tell>; keepAlive: boolean }
export interface BotsState {
  bots: Bot[]; jobs: Job[]; /** None from a DevCat before topics. */ topics?: Topic[];
  /** All cards that wait, the oldest first. None from DevCat 0.47 or older (which can't cancel one either). */ waiting?: Waiting[]; /** AI connection → no tokens until (ms). */ limits: Record<string, number>;
  settings: BotSettings; others: { computer: string; name: string; bots: Pick<Bot, "id" | "name" | "role" | "project" | "status" | "admin">[]; heardAt: number; waiting: number }[];
  keptAlive: boolean; running: boolean; version: string;
  /** It passes what the user writes in a topic on to its bots on other computers (DevCat 0.48 and later). */ passes?: boolean;
}
/** `agent`: one the bot started did it (its id). That one starts with "agent" (the text: what for) and ends with
 *  "agentEnd" (the text: "done", "failed" or "stopped"). */
export interface Step { at: number; kind: "start" | "text" | "tool" | "output" | "problem" | "agent" | "agentEnd"; text: string; agent?: string }
export interface JobLog { job: Job; steps: Step[]; total: number; session: { id: string; folder: string } | null }
export interface Found { label: string; path: string; command: string; folder: string; variables: string[]; ruleFiles: string[]; running: boolean; known: boolean }
/** "cancel": set aside, nothing runs and the bot isn't woken for it. */
export interface Answer { decision?: "allow" | "always" | "deny" | "cancel"; note?: string; answers?: Record<string, string> }

/** A chat with an agent that the user hands to a bot. `elsewhere`: the computer it was on, when that isn't the bot's. */
export interface Handed { task: string; agent: string; title: string; folder: string; branch: string; elsewhere: string; conversation: string }

export type Where = string | null | undefined;
const call = <T>(computer: Where, cmd: string, args: Record<string, unknown> = {}) => invoke<T>("bots_call", { computer: computer ?? null, cmd, args });

export const botsApi = {
  state: (c: Where) => call<BotsState>(c, "state"),
  chat: (c: Where, bot: string, before?: string, limit = 60) => call<{ items: Item[]; more: boolean }>(c, "chat", { bot, before: before ?? null, limit }),
  topic: (c: Where, topic: string, before?: string, limit = 60) => call<{ items: Said[]; more: boolean }>(c, "topic", { topic, before: before ?? null, limit }),
  /** Make a topic, or (`topic`) change one. Its id. */
  topicSave: (c: Where, p: { topic: string | null; projectId: string; name: string; about: string; bots: TopicMember[] }) => call<string>(c, "topic_save", p),
  topicDelete: (c: Where, topic: string) => call<void>(c, "topic_delete", { topic }),
  log: (c: Where, job: string, from = 0) => call<JobLog>(c, "log", { job, from }),
  file: (c: Where, bot: string, file: string) => call<{ data: string }>(c, "file", { bot, file }),
  /** Where a chat's file is kept on this computer. */
  filePath: (bot: string, file: string) => call<string>(null, "file_path", { bot, file }),
  attach: (bot: string, name: string, data: string) => call<string>(null, "attach", { bot, name, data }),
  /** `topic`: written in that topic's group chat. `all`: one id for the same message to several bots there. */
  send: (c: Where, bot: string, text: string, files: string[] = [], topic?: string, all?: string) => call<void>(c, "send", { bot, text, files, topic: topic ?? null, all: all ?? null }),
  /** The same, to bots of the topic that run on other computers than `c`, by name: `c` passes it on. */
  pass: (c: Where, to: string[], text: string, topic: string, all?: string) => call<void>(c, "send", { to, text, topic, all: all ?? null }),
  handOver: (c: Where, bot: string, chat: Handed) => call<void>(c, "hand_over", { bot, chat }),
  answer: (c: Where, bot: string, item: string, answer: Answer) => call<void>(c, "answer", { bot, item, answer }),
  stop: (c: Where, bot: string) => call<void>(c, "stop", { bot }),
  cancel: (c: Where, job: string) => call<void>(c, "cancel", { job }),
  pause: (c: Where, bot: string, paused: boolean) => (c ? call<void>(c, "pause", { bot, paused }) : call<void>(null, "set", { bot, patch: { paused } })),
  admin: (p: { projectId: string; project: string; folder: string; accounts: Account[] }) => call<Bot>(null, "admin", p),
  set: (bot: string, patch: Partial<Pick<Bot, "accounts" | "effort" | "mode" | "fullAccess" | "hours" | "plans" | "paused" | "telegram">>) => call<void>(null, "set", { bot, patch }),
  change: (bot: string, told: Told, what: string) => call<Change[]>(null, "change", { bot, told, what }),
  undo: (bot: string, change: string) => call<void>(null, "undo", { bot, change }),
  remove: (c: Where, bot: string) => call<void>(c, "delete", { bot }),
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
