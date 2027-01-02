// Shapes the computer sends (desktop types are shared with ../../../src/lib/types).
export type {
  CellValue, ColumnDef, ConnectionConfig, ConnectionKind, HistoryEntry, NetProfile, NetStatus, Project, QueryResult,
  RowChange, SavedQuery, SessionMeta, ClaudeProject, TableDataPage, TableRef, TableStructure, TrafficSample, TreeNode, AiProvider, AiUsage,
  AgentChatInfo, AiConversation, AiSession, AiSessions,
} from "../../../src/lib/types";
import type { AiSession, CellValue, TableRef } from "../../../src/lib/types";

export interface PtyInfo {
  id: string;
  cwd: string;
  program: string;
  agent: boolean;
  /** "desktop" | "phone:<name>" */
  origin: string;
  startedAt: number;
  cols: number;
  rows: number;
  /** The agent's session it was started on, if its arguments name one (DevCat since 0.40). */
  session?: string | null;
  /** The coding agent other than Claude Code it runs: "antigravity", "codex"… (DevCat after 0.43). */
  agentKind?: string | null;
}

export interface AgentStatus {
  ptyId: string;
  cwd?: string | null;
  sessionId?: string | null;
  status: "working" | "idle" | "waiting";
  since: number;
  message?: string | null;
  lastTurnMs?: number | null;
}

export interface HostInfo { id: string; name: string; os: string; appVersion: string; addrs: string[] }

export interface AuditEntry { at: number; device: string; deviceName: string; action: string; detail?: string | null; ok: boolean }

export interface NotifySettings { onDone: boolean; onInput: boolean; minSeconds: number; onlyWhenAway: boolean }

export interface K8sObject {
  kind?: string;
  metadata: { name: string; namespace?: string; creationTimestamp?: string; labels?: Record<string, string> };
  spec?: any;
  status?: any;
}

/** A Claude Code chat a phone started (the computer's remote/claude_chat.rs), in the `agents` answer
 *  and in `claude-chat` events. An older computer has none. */
export interface ClaudeChatRow {
  runId: string;
  sessionId?: string | null;
  cwd: string;
  providerId: string;
  /** The first message sent to it. */
  title: string;
  busy: boolean;
  /** What it asks, while it waits for a permission answer. */
  waiting?: string | null;
  /** When the last message went to it. */
  since: number;
  /** When its program was started. An older computer sends none. */
  startedAt?: number;
  /** This phone started it: only it can answer. */
  mine: boolean;
}

/** The bottom tabs: Chats ("agents"), Bots, Terminal, Files, Tools, More. */
export type TabRoot = "agents" | "bots" | "terminals" | "fileshome" | "tools" | "more";

export type Route =
  | { s: "loading" }
  | { s: "welcome" }
  | { s: "weblanding"; link: string }
  | { s: "scan" }
  | { s: "paste"; link?: string }
  | { s: "pairing"; link: string; addr?: string | null }
  | { s: "computers" }
  | { s: TabRoot }
  /** Opened from the Tools tab. */
  | { s: "data" }
  | { s: "network" }
  | { s: "cluster" }
  | { s: "terminal"; id: string }
  | { s: "newchat"; cwd?: string }
  | { s: "sessions"; cwd?: string }
  | { s: "transcript"; cwd: string; sessionId: string; title: string }
  | { s: "conversation"; cwd: string; session: AiSession }
  /** One sub-agent of a Claude Code session, view only (subagents.tsx); `pty`: the terminal whose
   *  chat it was opened from. */
  | { s: "subagent"; cwd: string; sessionId: string; agentId: string; pty?: string; /** The run of the phone's chat it was opened from: followed here too. */ runId?: string }
  /** A DevCat Agent chat: `sessionId` null = a new one; `first` = a message to send right away;
   *  `ghost`: a ghost chat (no project, keeps nothing, ends when this screen closes). */
  | { s: "agentchat"; cwd: string; providerId: string; sessionId: string | null; first?: string; firstFiles?: File[]; ghost?: boolean; /** A new chat that has its id now. */ started?: boolean }
  /** Claude Code as a chat (claudechat.tsx): `providerId` "" = the built-in Claude Code, else a
   *  Claude Code connection (its own login); `sessionId` = the session to resume, null = a new one. */
  | { s: "claudechat"; cwd: string; providerId: string; sessionId: string | null; /** A run to follow (from the list): it may have no session id yet. */ runId?: string; /** The run the chat follows now, kept while other screens are over it. */ held?: string; first?: string; firstFiles?: File[] }
  | { s: "browse"; connId: string; path: string[]; title: string }
  | { s: "rows"; connId: string; table: TableRef }
  | { s: "row"; connId: string; table: TableRef; row: Record<string, CellValue> | null; pk: string[] }
  | { s: "query"; connId: string; database?: string | null; schema?: string | null; sql?: string }
  | { s: "rediskey"; connId: string; database: string | null; key: string | null }
  | { s: "netlog"; id: string; name: string }
  | { s: "pod"; connId: string; namespace: string; name: string }
  | { s: "notify" }
  | { s: "help" }
  | { s: "activity" }
  | { s: "machine" }
  /** `root`: the project folder it was opened from (paths are copied relative to it). */
  | { s: "files"; dir: string; root?: string }
  | { s: "file"; path: string; root?: string }
  /** Changes, commit and push of the repository `cwd` is in; without it, the projects to pick from. */
  | { s: "git"; cwd?: string }
  /** The user's bots (bots.tsx): a project's last day, a topic's group chat, one bot's chat, a
   *  task's steps, and what a bot is told. */
  | { s: "botteam"; projectId: string }
  | /** `item`: shown at that entry. `botId`: its chat, if the topic is gone. */ { s: "botroom"; topic: string; item?: string; botId?: string; /** What waits for an answer, instead of the chat. */ tab?: "review" }
  | { s: "botchat"; botId: string; item?: string; tab?: "review" }
  | { s: "botjob"; botId: string; job: string }
  | { s: "botabout"; botId: string }
  /** The first bots of the computer: which project. */
  | { s: "botstart" };
