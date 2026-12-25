// Mirrors src-tauri/src/models.rs and src-tauri/src/db/mod.rs. Keep in sync.

export type ConnectionKind =
  | "postgres" | "mysql" | "sqlite" | "mssql" | "mongodb" | "redis"
  | "kubernetes" | "rabbitmq"
  /** A Docker engine, through the `docker` CLI: this computer's, a context, or a remote host. */
  | "docker"
  /** Saved SSH login (terminal, SFTP, agents on the host). Desktop only: see AGENTS.md. */
  | "ssh"
  /** Any database with a JDBC driver jar, through DevCat's Java helper (src-tauri/src/db/jdbc.rs). */
  | "jdbc";

export const DATABASE_KINDS: ConnectionKind[] = ["postgres", "mysql", "sqlite", "mssql", "mongodb", "redis", "jdbc"];
export const INFRA_KINDS: ConnectionKind[] = ["kubernetes", "rabbitmq", "docker", "ssh"];

export interface SshConfig {
  enabled: boolean;
  host: string;
  port: number;
  user: string;
  auth: "password" | "key";
  keyPath?: string | null;
  password?: string | null;
}

export interface ConnectionConfig {
  id: string;
  name: string;
  kind: ConnectionKind;
  host: string;
  port?: number | null;
  user: string;
  password?: string | null;
  /** Default db. Redis: db index. RabbitMQ: vhost. */
  database?: string | null;
  /** SQLite file, or kubeconfig path for Kubernetes. */
  filePath?: string | null;
  /** Full URI override (e.g. mongodb+srv://...). */
  url?: string | null;
  sslMode?: string | null;
  ssh?: SshConfig | null;
  color?: string | null;
  /** Legacy free-text group; migrated to projects by the backend. Don't use. */
  group?: string | null;
  /** Project (sidebar folder) this connection belongs to. */
  projectId?: string | null;
  /** Kubernetes: { context }. RabbitMQ: { managementPort, useTls }. Docker: { context } (`host`, when set, overrides it).
   *  SSH: { keyPath, jump, startDir, startup, forwards, parent (a variant of that session:
   *  features/ssh/variants.ts) } (host = name, IP or ~/.ssh/config alias). */
  options: Record<string, string>;
  readOnly: boolean;
  /** What agents may do with it: off (hidden from every agent), read (MCP agents only read) or full.
   *  Missing on connections saved before the setting: they follow the project's `mcpWrites`. */
  mcpAccess?: McpAccess | null;
  /** Ask in DevCat's window before an agent over MCP changes data here. */
  mcpConfirm?: boolean | null;
}

export type McpAccess = "off" | "read" | "full";

/** User-created folder that groups connections in the sidebar. */
/** Markdown note; projectId null = General (shown in every project). Times are Unix ms. */
export interface Note {
  id: string;
  projectId: string | null;
  body: string;
  pinned: boolean;
  createdAt: number;
  updatedAt: number;
}

/** Page review (the Review tab). One comment on one element of the reviewed page. */
export interface ReviewNote {
  n: number;
  /** Stays the note's own while `n` follows the list. */
  uid: number;
  /** Path of the page (URL review) or the file's relative path (file review). */
  page: string;
  /** Width of the page area when the note was made. */
  width: number;
  selector: string;
  text: string;
  source: string | null;
  style: string | null;
  comment: string;
  /** Image files added to the note in DevCat, by name (left out when none). */
  images?: string[];
}

export type ReviewTarget = { kind: "url"; origin: string } | { kind: "file"; root: string; rel: string };

export interface ReviewDoc {
  target: ReviewTarget;
  firstPage: string;
  width: number;
  height: number;
  notes: ReviewNote[];
}

export interface ReviewInfo {
  id: string;
  title: string;
  doc: ReviewDoc;
}

/** A review as text, and the revision of its notes that text shows. */
export interface ReviewRendered {
  text: string;
  rev: number;
}

/** `review://changed` payload. */
export interface ReviewChanged {
  id: string;
  doc: ReviewDoc;
  missing: number[];
  saved: boolean;
}

/** One console entry of a reviewed page (telemetry.rs), without credentials. */
export interface ReviewLogEntry {
  id: number;
  /** Which load of the page it belongs to. */
  section: number;
  level: "error" | "warn" | "info" | "log" | "debug";
  text: string;
  /** `src/auth.ts:42:7`. */
  at: string | null;
  time: number;
}

/** One request of a reviewed page; its headers and body come from `reviewRequest`. */
export interface ReviewRequest {
  id: number;
  section: number;
  kind: string;
  method: string;
  url: string;
  /** 0: no answer, or not known. */
  status: number;
  ms: number | null;
  size: number | null;
  mime: string | null;
  time: number;
  error: string | null;
  failed: boolean;
}

export interface ReviewRequestDetail {
  requestHeaders: [string, string][];
  responseHeaders: [string, string][];
  body: string | null;
  bodyCut: boolean;
}

/** `review://log` payload (with the review's `id`): how much there is; `errors` since the last load. */
export interface ReviewLogCounts { errors: number; console: number; network: number; section: number; last: number }

export interface ReviewLogPart { console: ReviewLogEntry[]; network: ReviewRequest[]; counts: ReviewLogCounts; last: number }

/** `review://page` payload: a page finished loading; `inspectable` is false on other origins. */
export interface ReviewPage {
  id: string;
  url: string;
  inspectable: boolean;
}

export interface Project {
  id: string;
  name: string;
  color?: string | null;
  description?: string | null;
  order: number;
  /** Code folders: agents there get the project's connections (without, they're everyone's). */
  folders?: string[];
  /** Agents over MCP may change data on its connections that have no AI access of their own. */
  mcpWrites?: boolean;
  /** Git remotes (`github.com/acme/shop`): a clone the user allows counts as a code folder. */
  remotes?: string[] | null;
  /** The only agents over MCP that reach what's in the project; empty: every agent. */
  agents?: string[] | null;
}

/** A clone of a project's git remote (src-tauri/src/project_clones.rs). */
export interface ProjectClone { path: string; remote: string; project: string }

/** The clones that wait for the user's yes, and the ones they answered. */
export interface ProjectClones { waiting: ProjectClone[]; allowed: ProjectClone[]; refused: ProjectClone[] }

/** A change an agent waits to run (src-tauri/src/mcp_gate.rs). */
export interface McpApproval {
  id: string;
  agent: string;
  connection: string;
  tool: string;
  statement: string;
}

/** Sync MCP: what it changes (or changed) in the coding agents' configs. */
export interface McpSyncPlan {
  changes: { agent: string; file: string; scope: string; action: "add" | "update" | "remove" | "unchanged" }[];
  /** Other MCP servers that reach one of the user's connections; ticked ones get replaced. */
  lookalikes: { id: string; agent: string; file: string; scope: string; server: string; connection: string }[];
  agents: string[];
  /** Agents the user switched off: DevCat removes its server from them and leaves them alone. */
  off: string[];
  /** Agents found that the user neither ticked nor switched off yet: DevCat leaves them alone. */
  offered: string[];
  notes: string[];
  enabled: boolean;
  /** "Not now": to setting it up, or once synced to every agent in `offered`. */
  dismissed: boolean;
}

/** One tool call an agent made through `devcat mcp` (the MCP activity log). */
export interface McpAuditEntry {
  at: number;
  /** claude-code, codex, cursor, gemini… */
  client: string;
  tool: string;
  connection?: string | null;
  detail?: string | null;
  project?: string | null;
  ok: boolean;
  error?: string | null;
  ms: number;
}

/** Shared memory: where a memory lives (every project, a DevCat project, or a repository). */
export type MemoryPlace = { kind: "global" } | { kind: "project"; id: string } | { kind: "folder"; id: string };
export type MemoryKind = "user" | "feedback" | "project" | "reference";

export interface Memory {
  name: string;
  description: string;
  kind: MemoryKind;
  body: string;
  /** The agent that wrote it: claude-code, codex, gemini, devcat-agent, you… */
  origin: string;
  updated: string;
  /** Copied from this Claude Code memory file. */
  source?: string;
  place: MemoryPlace;
}

export interface PlaceMemories { place: MemoryPlace; label: string; memories: Memory[]; handoffs: number }

/** "Sync Claude memory to all agents": what happens to each Claude Code memory. */
export interface ClaudeImportItem {
  id: string;
  folder: string;
  name: string;
  description: string;
  kind: MemoryKind | "";
  /** Goes to every project (else to its folder's project). */
  global: boolean;
  target: string;
  status: "new" | "changed" | "same" | "conflict" | "removed";
  note?: string;
}

export interface ClaudeImportPlan { items: ClaudeImportItem[]; notes: string[]; synced: boolean; auto: boolean; rules: boolean; rulesFiles: string[] }

export interface MemorySyncReport { imported: number; updated: number; removed: number; agents: string[]; rulesFiles: string[]; notes: string[] }

/** A computer the memory is shared with (src-tauri/src/memory/sync). */
export interface MemoryPeer {
  /** Its sync id (public key). */
  id: string;
  name: string;
  os: string;
  pairedAt: number;
  lastSync?: number | null;
  /** What the last sync moved ("2 received, 1 sent"). */
  lastResult?: string | null;
  /** Why the last sync this computer started failed. */
  lastError?: string | null;
  syncing: boolean;
}
export interface MemoryPairRequest { requestId: string; peerId: string; name: string; os: string }
export interface MemoryTicket { ticket: string; code: string; expiresAt: number }
export interface MemoryPeersStatus { running: boolean; name: string; peers: MemoryPeer[]; pending: MemoryPairRequest[]; ticket?: MemoryTicket | null }
export interface MemoryPeerReport { received: number; sent: number; deleted: number; conflicts: number; skipped: number; elsewhere: number }
export interface MemorySyncActivity { at: number; device: string; deviceName: string; action: string; detail?: string; ok: boolean }

export type NodeKind =
  | "database" | "schema" | "folder" | "table" | "view" | "materializedView"
  | "function" | "procedure" | "trigger" | "sequence" | "index" | "foreignKey" | "column"
  | "event" | "collection" | "key" | "keyGroup" | "user";

export interface TableRef {
  database?: string | null;
  schema?: string | null;
  name: string;
}

export interface TreeNode {
  path: string[];
  label: string;
  kind: NodeKind;
  hasChildren: boolean;
  detail?: string | null;
  table?: TableRef | null;
}

/** Sidebar bookmark: one node of a connection's object tree. */
export interface Bookmark {
  id: string;
  connectionId: string;
  /** Tree path of the node, as passed to `children`. */
  path: string[];
  /** The node's label when it was bookmarked. */
  label: string;
  kind: NodeKind;
  /** What to open (database / schema / name), copied from the node. */
  table?: TableRef | null;
  order: number;
}

export interface ColumnInfo { name: string; typeName: string }

export type CellValue = string | number | boolean | null | object;

export interface QueryResult {
  statement: string;
  columns: ColumnInfo[];
  rows: CellValue[][];
  rowsAffected?: number | null;
  elapsedMs: number;
  truncated: boolean;
  message?: string | null;
}

export interface ExecOptions {
  database?: string | null;
  schema?: string | null;
  maxRows?: number | null;
  /** Don't record in query history (internal/background queries). Frontend-only flag. */
  skipHistory?: boolean;
}

export interface SortSpec { column: string; desc: boolean }

export interface TableDataRequest {
  table: TableRef;
  offset: number;
  limit: number;
  /** SQL WHERE expression, or Mongo JSON filter. */
  filter?: string | null;
  sort: SortSpec[];
}

export interface TableDataPage {
  result: QueryResult;
  total?: number | null;
  primaryKey: string[];
}

export interface ColumnDef {
  name: string;
  dataType: string;
  nullable: boolean;
  default?: string | null;
  isPrimaryKey: boolean;
  autoIncrement: boolean;
  comment?: string | null;
  ordinal: number;
}

export interface IndexDef {
  name: string;
  columns: string[];
  unique: boolean;
  primary: boolean;
  method?: string | null;
}

export interface ForeignKeyDef {
  name: string;
  columns: string[];
  refSchema?: string | null;
  refTable: string;
  refColumns: string[];
  onUpdate?: string | null;
  onDelete?: string | null;
}

export interface TableStructure {
  table?: TableRef | null;
  columns: ColumnDef[];
  indexes: IndexDef[];
  foreignKeys: ForeignKeyDef[];
  comment?: string | null;
}

export interface SchemaSnapshot {
  tables: TableStructure[];
  views: [TableRef, string][];
}

export type RowChange =
  | { op: "insert"; values: Record<string, CellValue> }
  | { op: "update"; key: Record<string, CellValue>; values: Record<string, CellValue> }
  | { op: "delete"; key: Record<string, CellValue> };

/** `generic`: standard SQL, for JDBC databases. */
export type Dialect = "postgres" | "mysql" | "sqlite" | "mssql" | "generic" | "none";

export function dialectOf(kind: ConnectionKind): Dialect {
  switch (kind) {
    case "postgres": case "mysql": case "sqlite": case "mssql": return kind;
    case "jdbc": return "generic";
    default: return "none";
  }
}

/** Redis key value as returned by db_get_key. */
export interface RedisKeyValue {
  key: string;
  type: "string" | "list" | "set" | "zset" | "hash" | "stream" | "none" | string;
  /** seconds, -1 = no expiry */
  ttl: number;
  length?: number;
  /** string: string; list/set: string[]; zset: [member, score][]; hash: Record<string,string>; stream: entries */
  value: unknown;
}

export interface HistoryEntry {
  id: string;
  connectionId: string;
  database?: string | null;
  query: string;
  executedAt: string;
  elapsedMs: number;
  success: boolean;
  error?: string | null;
}

export interface SavedQuery {
  id: string;
  name: string;
  connectionId?: string | null;
  database?: string | null;
  query: string;
  updatedAt: string;
}

export type ExportFormat = "csv" | "json" | "sql" | "xlsx";

// ---- Network profiles (mirror src-tauri/src/network/mod.rs)

/** "k8s" = Kubernetes port-forward(s) through one of DevCat's Kubernetes connections. */
export type NetKind = "ssh" | "openvpn" | "wireguard" | "k8s";

export interface PortForward {
  /** SSH: "local" = -L bindPort:remoteHost:remotePort ; "dynamic" = SOCKS5 proxy on bindPort.
   *  Kubernetes: "service" | "pod" named remoteHost in `namespace`. */
  kind: "local" | "dynamic" | "service" | "pod";
  /** 0 = pick a free port */
  bindPort: number;
  remoteHost: string;
  remotePort: number;
  /** Kubernetes forwards: "" = the connection's default namespace. */
  namespace?: string;
}

export interface NetProfile {
  id: string;
  name: string;
  kind: NetKind;
  projectId?: string | null;
  color?: string | null;
  autoConnect: boolean;
  ssh?: SshConfig | null;
  forwards: PortForward[];
  vpnUser?: string | null;
  /** write-only: sent on save, stored in the keychain */
  vpnPassword?: string | null;
  summary?: string | null;
  options: Record<string, string>;
  /** What agents may do with it: off hides it, read (default) shows its status and lets them
   *  connect it, full also disconnect and edit it. */
  mcpAccess?: McpAccess | null;
}

export interface NetProfileFull { profile: NetProfile; configText?: string | null }

export type NetState = "disconnected" | "connecting" | "connected" | "disconnecting" | "error";

export interface NetStatus {
  id: string;
  state: NetState;
  since?: string | null;
  detail?: string | null;
  error?: string | null;
  localPorts: number[];
}

export interface NetTools {
  openvpn?: string | null;
  wireguard?: string | null;
  elevation: "osascript" | "pkexec" | "uac" | "none";
  installHints: Record<string, string>;
  /** Tools DevCat can install itself (Windows), with the version it would install. */
  installable?: Record<string, string>;
}

/** Passwordless VPN helper (mirror of network/helper.rs HelperStatus). */
export interface NetHelperStatus {
  /** macOS / Linux */
  supported: boolean;
  /** helper is root-owned and the sudoers rule exists */
  installed: boolean;
  /** `sudo -n` works without a prompt and the helper speaks this DevCat's protocol */
  upToDate: boolean;
  helperVersion?: string | null;
  /** this DevCat ships an OpenVPN the helper doesn't have yet (or an older copy): Update helper installs it */
  openvpnUpdate?: boolean;
  appVersion: string;
  helperPath: string;
  sudoersPath: string;
  /** the rule setup writes (null if the account name can't be used in sudoers) */
  sudoersLine?: string | null;
  /** why the helper can't run OpenVPN / WireGuard here (null = it can) */
  openvpnIssue?: string | null;
  wireguardIssue?: string | null;
}

/** A saved SSH session's port forward (options.forwards). "local" = -L, "remote" = -R, "dynamic" = -D. */
export interface SessionForward { kind: "local" | "remote" | "dynamic"; localPort: number; remoteHost: string; remotePort: number }
export interface ForwardStatus { connId: string; state: "starting" | "running" | "stopped" | "error"; error: string | null; forwards: string[] }
export interface SshConfigHost { alias: string; host: string; port: number; user?: string | null; identityFile?: string | null }

/** One traffic sample (1/s) for a connected network profile; live via the "net-traffic" event. */
export interface TrafficSample {
  id: string;
  /** unix ms */
  at: number;
  /** bytes per second */
  rxRate: number;
  txRate: number;
  rxTotal: number;
  txTotal: number;
}

// ---- AI connections (mirror src-tauri/src/ai/mod.rs)

export type AiKind = "claude" | "cursor" | "codex" | "gemini" | "antigravity" | "copilot" | "aider" | "opencode" | "commandcode" | "hermes" | "custom" | "agent";
/** Hermes Agent: the model and provider it runs with ("" = what Hermes has set up). `baseUrl`: the `custom` provider's address. */
export interface HermesSettings { model: string; provider: string; baseUrl: string }
/** How an Antigravity (`agy`) connection authenticates. */
export type AntigravityAuth = "oauth" | "adc" | "api-key";
/** Authentication settings for an Antigravity (`agy`) connection. */
export interface AntigravitySettings { auth: AntigravityAuth; credentialsFile: string; project: string; location: string; baseUrl: string }
/** Model API of a DevCat Agent connection. */
/** A model a DevCat Agent API offers; `context` = its window in tokens, when known. */
/** A model an agent connection offers; `price` is its list price in US dollars per million tokens. */
export interface AgentModel { id: string; context: number | null; price?: { input: number; output: number; cacheRead: number | null } | null }

export interface AgentSettings { protocol: "openai-chat" | "openai-responses" | "anthropic"; baseUrl: string; model: string; /** Steps per turn before it pauses; 0 = no limit, absent = 200. */ maxSteps?: number | null; /** Coding agents may hand it work (`agent_delegate`). */ delegate?: boolean; /** Looks back over chats and saves what's worth keeping to memory. */ learn?: boolean; /** Another DevCat Agent connection's id, used while this one's provider fails. */ fallback?: string | null; /** Most tokens a reply may take; absent = 16000. */ maxTokens?: number | null; /** Ask the model not to think (Anthropic-style APIs). */ thinkingOff?: boolean }
export interface AiEnvVar { key: string; value: string }
/** Saved AI connection: the coding-agent CLI the AI workspace terminal runs. */
export interface AiProvider {
  /** "" = new. "claude" = the built-in Claude Code profile. */
  id: string;
  name: string;
  kind: AiKind;
  /** Program override (name on PATH or path); null = the kind's default binary. */
  command?: string | null;
  args: string[];
  env: AiEnvVar[];
  /** Variable the API key is passed in (null = the kind's default). */
  apiKeyEnv?: string | null;
  /** Write-only: a key to store in the keychain, "" = remove it, undefined = keep. */
  apiKey?: string | null;
  /** Read-only. */
  hasApiKey?: boolean;
  builtin?: boolean;
  /** DevCat Agent only. */
  agent?: AgentSettings | null;
  /** Hermes Agent only. */
  hermes?: HermesSettings | null;
  /** Antigravity only. */
  antigravity?: AntigravitySettings | null;
  /** Claude Code (not the built-in one) and Antigravity (OAuth): a login of its own, for another account. */
  ownLogin?: boolean;
  /** Read-only: the email a Claude Code or own-login Antigravity connection is logged in with. */
  login?: string | null;
}
/** One plan limit (mirror src-tauri/src/ai/usage.rs). */
export interface UsageWindow { label: string; /** Used, 0–100. */ percent: number; resetsAt?: string | null }
/** How much of a Claude Code / Antigravity connection's plan is used. */
export interface AiUsage {
  providerId: string;
  kind: AiKind;
  plan?: string | null;
  windows: UsageWindow[];
  /** The most used window, 0–100. */
  percent?: number | null;
  /** Why there are no numbers. */
  error?: string | null;
  /** Unix ms read. */
  at: number;
}
export interface AiDetect {
  kind: AiKind;
  providerId?: string | null;
  program: string;
  /** null = not installed / not found. */
  path?: string | null;
  version?: string | null;
  installHint?: string | null;
  error?: string | null;
}

// ---- Claude Code workspace (mirror src-tauri/src/claude/mod.rs)

export type ClaudePermissionMode = "manual" | "acceptEdits" | "auto" | "plan" | "dontAsk" | "bypassPermissions";

export interface ClaudeInfo { path?: string | null; version?: string | null; account?: unknown; models?: unknown }
export interface ClaudeStartOptions {
  model?: string | null; permissionMode?: ClaudePermissionMode | null; resume?: string | null; fork?: boolean;
  /** A Claude Code AI connection to run with (its own login); null = the built-in Claude Code. */
  providerId?: string | null;
}
/** A live Claude Code chat run (`claude_run_info`). */
export interface ClaudeRunInfo {
  sessionId?: string | null; cwd: string; model?: string | null; permissionMode?: string | null; busy: boolean;
  /** Prompts waiting for an answer: request id → the `can_use_tool` request. */
  pendingPermissions: Record<string, ClaudeMsg>;
  /** When its program was started (ms, the computer's clock). An older computer sends none. */
  startedAt?: number;
}
export interface ClaudeProject { cwd: string; sessionCount: number; lastActive?: string | null }
/** A folder with past sessions of an agent other than Claude Code. */
export interface AiFolder { cwd: string; lastActive?: string | null }
export interface SessionMeta {
  id: string; title: string; firstPrompt?: string | null; lastPrompt?: string | null;
  createdAt?: string | null; updatedAt?: string | null; messageCount: number; gitBranch?: string | null; costUsd?: number | null;
  /** Tokens the session's context holds: what each further step reads again. */
  contextTokens?: number | null;
}
/** A past session of any coding agent (ai/history.rs). */
export interface AiSession extends SessionMeta {
  kind: AiKind;
  /** The connection whose own login it belongs to (Antigravity accounts); absent: any of its kind. */
  providerId?: string | null;
  /** The CLI's arguments that go on with it; empty: it can't resume one session. */
  resume: string[];
}
/** `notes`: agents whose history can't be read, and why (`failed`: it is there, but reading it failed). */
export interface AiSessions { sessions: AiSession[]; notes: { kind: AiKind; why: string; failed: boolean }[] }
/** A conversation as Markdown; `hidden`: values that looked like secrets were left out. */
export interface AiConversation { markdown: string; messages: number; hidden: boolean }
/** Raw stream-json object from the CLI (system / assistant / user / stream_event / result / control_*). */
export type ClaudeMsg = { type: string; subtype?: string; [k: string]: unknown };

export interface FileEntry { name: string; path: string; isDir: boolean; size: number; modified?: string | null; git?: string | null; ignored: boolean; /** directory is a nested git repo (has .git) */ isRepo?: boolean }
export interface SheetData { name: string; rows: string[][]; truncated: boolean; /** why the sheet could not be read (no rows then) */ error?: string | null }
export interface FilePreview {
  kind: "text" | "markdown" | "image" | "pdf" | "sheet" | "csv" | "docx" | "binary" | "too_large";
  path: string; mime?: string | null; size: number; text?: string | null; language?: string | null;
  dataBase64?: string | null; sheets?: SheetData[] | null; truncated: boolean;
  /** kind "text" only: may be edited and saved with fsWriteText */
  editable: boolean; readonlyReason?: string | null;
  /** on-disk version token for conflict detection (pass back to fsWriteText) */
  version?: string | null; lineEnding?: "lf" | "crlf" | null;
  /** a UTF-16 text file (saving keeps it); unset for UTF-8 */
  encoding?: "utf-16le" | "utf-16be" | null;
}
export interface GitFile { path: string; oldPath?: string | null; index: string; worktree: string }
export interface GitStatus { isRepo: boolean; root?: string | null; branch?: string | null; ahead: number; behind: number; files: GitFile[] }
export interface FileVersions { original: string; modified: string; binary: boolean }

// ---- git tools (mirror src-tauri/src/gitx/mod.rs)
export interface GitRepo {
  path: string; name: string; rel: string; parent?: string | null; isSubmodule: boolean;
  branch?: string | null; upstream?: string | null; ahead: number; behind: number; changes: number;
  headSha?: string | null; error?: string | null;
}
export interface GitLogQuery { rev?: string | null; all?: boolean; path?: string | null; search?: string | null; author?: string | null; skip?: number; limit?: number | null }
export type GitRefKind = "head" | "branch" | "remote" | "tag" | "detached" | "stash";
export interface GitRefLabel { name: string; kind: GitRefKind }
export interface GitCommit { sha: string; short: string; parents: string[]; author: string; email: string; time: number; subject: string; refs: GitRefLabel[] }
export interface GitCommitFile { path: string; oldPath?: string | null; status: string; additions?: number | null; deletions?: number | null; binary: boolean }
export interface GitCommitDetail { commit: GitCommit; body: string; committer: string; committerEmail: string; commitTime: number; files: GitCommitFile[] }
export interface BlameCommit { sha: string; author: string; email: string; time: number; summary: string; filename: string; uncommitted: boolean }
export interface BlameLine { line: number; sha: string; origLine: number }
export interface GitBlame { content: string; lines: BlameLine[]; commits: Record<string, BlameCommit> }
export interface GitBranch { name: string; fullRef: string; sha: string; current: boolean; upstream?: string | null; ahead: number; behind: number; subject: string; time: number }
export interface GitTag { name: string; sha: string; annotated: boolean; subject: string; time: number }
export interface GitRemote { name: string; url: string }
export interface GitRefs { current?: string | null; headSha?: string | null; local: GitBranch[]; remote: GitBranch[]; tags: GitTag[]; remotes: GitRemote[]; operation?: string | null }
export interface GitStash { index: number; name: string; sha: string; message: string; time: number }
export type CommitAction = "checkout" | "cherry-pick" | "revert" | "reset-soft" | "reset-mixed" | "reset-hard";
export interface RemoteOpts { remote?: string | null; rebase?: boolean; setUpstream?: boolean; force?: boolean; tags?: boolean }

// ---- app updates (mirror src-tauri/src/updater.rs)
export interface UpdateInfo { version: string; currentVersion: string; date?: string | null; notes?: string | null; canInstall: boolean }

// ---- keep awake (mirror src-tauri/src/keep_awake.rs)
/** `lid`: also with the lid closed (macOS: system sleep is off while it's on). */
export interface KeepAwakeState { on: boolean; until?: number | null; lid?: boolean; /** Turns on when DevCat starts. */ onStart?: boolean }

// ---- DevCat Agent (crates/harness) ----
export type AgentPolicy = "plan" | "ask" | "auto-edit" | "bypass";
/** `confirm`: allows a call that can't be undone (`AgentApprovalRequest.confirm`) with what the user typed. */
/** `allow-rule`: allows it, and what `AgentApprovalRequest.always` names in this project from now on. */
export type AgentDecision = { decision: "allow" } | { decision: "allow-for-session" } | { decision: "allow-rule" } | { decision: "deny"; reason?: string | null } | { decision: "confirm"; text: string };
export interface AgentUsage { input_tokens: number; output_tokens: number; cache_read_tokens: number }
export type AgentBlock =
  | { type: "text"; text: string }
  | { type: "thinking"; text: string; signature?: string }
  | { type: "tool_use"; id: string; name: string; input: Record<string, unknown> }
  | { type: "tool_result"; tool_use_id: string; content: string; is_error?: boolean }
  | { type: "image"; media_type: string; data: string };
/** One line of a session log. */
export type AgentSessionEvent =
  | { event: "meta"; id: string; cwd: string; created_ms: number }
  /** `context`: what hooks added for the model; `hook`: not from the user but from a hook (its event). */
  | { event: "user"; text: string; images?: AgentBlock[]; context?: string[]; hook?: string }
  | { event: "assistant"; content: AgentBlock[]; model: string; usage: AgentUsage }
  /** `usage`: tokens the calls used themselves (helpers started with `subagent`); `took_ms`: how long each call took. */
  /** `image_of`: the call each image block in `results` came from (older sessions don't say). */
  | { event: "tool_results"; results: AgentBlock[]; usage?: AgentUsage; took_ms?: number[]; image_of?: string[] }
  /** The model didn't take the images of the next step (as the live `imagesRefused`). */
  | { event: "images_unseen"; calls?: string[]; blind?: boolean }
  | { event: "approval"; tool_use_id: string; tool: string; allowed: boolean; by: string }
  | { event: "interrupted"; reason: string }
  | { event: "title"; title: string }
  /** `kept`: the user's last messages, not answered yet, stay in the conversation after the summary. */
  | { event: "compacted"; summary: string; model: string; usage: AgentUsage; tokens_before: number; kept?: number };
export interface AgentContext {
  rules: string[]; skills: string[]; mcp: { name: string; tools: number }[]; notices: string[]; mcpLoading: boolean; connections?: string[];
  /** The connection the chat was opened from (its name and kind): the chat is about it. */
  focus?: string | null; focusKind?: string | null;
  /** A ghost chat: nothing of it is kept once it closes. */
  ghost?: boolean;
  /** Hook files that run in this chat ("~/.claude/settings.json (2)"). */
  hooks?: string[];
  /** Hooks found but not allowed for this folder yet: they don't run until the user allows them. */
  hooksReview?: { files: string[]; commands: string[]; skipped: string[]; digest: string } | null;
  /** Allow rules in the project's own files the user hasn't accepted yet: they don't count. */
  rulesWaiting?: number;
  /** What's wrong with permission files that can't be read now. */
  rulesProblems?: string[];
  /** The folder is on an SSH host (its name): the agent's files and commands are there. */
  host?: string | null;
  /** That folder as the host resolved it (`ssh://…/home/me/app` for `ssh://…/~/app`). */
  hostFolder?: string | null;
}
/** `live`: while a turn runs, its events so far (after `events`); `seq`: the number of the last one
 *  (later `agent-event`s carry higher ones). */
export interface AgentOpened { sessionId: string; title: string; model: string; providerName: string; busy: boolean; events: AgentSessionEvent[]; usage: AgentUsage; context: AgentContext; live?: AgentLiveEvent[]; seq?: number; shells?: AgentShell[] }
/** A command the agent keeps running in the background of a chat. `code`: null when it was killed. */
export interface AgentShell { id: string; command: string; startedMs: number; endedMs: number | null; state: "running" | "ended" | "stopped"; code: number | null }
/** When a scheduled job runs: every N minutes, or at a time of day on some weekdays (1 = Monday … 7 = Sunday; none = every day). */
export type AgentJobSchedule = { kind: "every"; minutes: number } | { kind: "daily"; time: string; days: number[] };
export interface AgentJobRun { startedMs: number; sessionId: string | null; end: "answered" | "stepLimit" | "stopped" | "error" | null; error: string | null; finishedMs: number | null }
/** A scheduled DevCat Agent job: a prompt that runs on a schedule in a folder (src-tauri/src/agent_jobs.rs). */
export interface AgentJob {
  id: string; name: string; cwd: string; providerId: string; prompt: string; policy: AgentPolicy; schedule: AgentJobSchedule; enabled: boolean;
  /** Its commands run in the OS sandbox (macOS, Linux). */
  sandbox?: boolean;
  /** Newest first. */
  runs: AgentJobRun[];
  nextMs: number | null;
  /** From the list only: it's running now. */
  running?: boolean;
}
/** A logged event as written: `ms` is when (missing in logs from before the Trace view). */
export type AgentTraceEvent = AgentSessionEvent & { ms?: number };
/** A chat's log for the Trace view, and its helpers' logs by file name (the `subagent` call's id). */
export interface AgentTrace { events: AgentTraceEvent[]; helpers: Record<string, AgentTraceEvent[]>; path: string }
/** A DevCat Agent chat open on the computer (the phone's list; `origin`: "desktop" / "phone:<name>"). */
export interface AgentChatInfo { sessionId: string; cwd: string; title: string; providerId: string; providerName: string; origin: string; busy: boolean; waiting: string | null; since: number }
export interface AgentQuestion { toolUseId: string; question: string; options: string[] }
/** The plan the model puts to the user (the `plan_ready` tool, plan mode only). */
export interface AgentPlan { toolUseId: string; plan: string }
/** What the user says to a plan: start it in a mode, or keep planning (with what to change). */
export type AgentPlanAnswer = { choice: "start"; policy: "ask" | "auto-edit" } | { choice: "keep"; comment?: string | null };
/** `confirm`: the call can't be undone (dropping a database): the user types this to allow it. */
export interface AgentApprovalRequest { toolUseId: string; tool: string; kind: "read" | "edit" | "edit-outside" | "exec" | "fetch" | "query"; summary: string; input: Record<string, unknown>; confirm?: string; warning?: string;
  /** For a command: the permission rules "always allow" adds; `saves`: for the project, not only this chat. */
  always?: { rules: string[]; saves: boolean };
  /** Why a permission rule makes this call ask, whatever the mode. */
  rule?: string }
/** A permission rule in effect for a chat (`/permissions`). `on`: an allow rule from the project's files counts once accepted. */
export interface AgentPermissionRule { rule: string; effect: "allow" | "ask" | "deny"; source: "user" | "project" | "local" | "chat"; file: string; on: boolean; problem: string | null }
export interface AgentPermissions { rules: AgentPermissionRule[]; problems: string[]; note: string | null }
/** Payload of `agent-event`. */
export type AgentLiveEvent =
  | { type: "turnStart"; text: string; attachments?: string[] }
  | { type: "question"; question: AgentQuestion }
  | { type: "plan"; plan: AgentPlan }
  | { type: "context"; context: AgentContext }
  | { type: "text"; text: string }
  | { type: "thinking"; text: string }
  | { type: "toolStart"; id: string; name: string }
  /** What a call the model is still writing says so far: the short texts that are complete (`path`,
   *  `command`), the bytes that came, and the last lines of a long text. */
  | { type: "toolInput"; id: string; input: Record<string, unknown>; bytes: number; preview: string }
  | { type: "step"; content: AgentBlock[]; usage: AgentUsage }
  | { type: "compacting"; tokens_before: number }
  | { type: "compacted"; summary: string; tokens_before: number; usage: AgentUsage }
  /** Summarizing didn't work: the conversation is as it was (the turn goes on when it can). */
  | { type: "compactFailed"; message: string }
  /** The model's step is tried again: the provider was busy or the connection broke. What the
   *  step streamed so far is void and comes again. */
  | { type: "retry"; attempt: number; of: number; reason: string }
  | { type: "approval"; request: AgentApprovalRequest }
  | { type: "toolCall"; id: string; name: string; summary: string; input: Record<string, unknown> }
  | { type: "toolResult"; id: string; content: string; is_error: boolean; images?: AgentBlock[] }
  /** The model didn't take images. `calls`: the tool calls whose images it never had; `blind`: it takes none. */
  | { type: "imagesRefused"; calls?: string[]; blind?: boolean }
  /** What a running command printed since the last one of these (the end of a burst). */
  | { type: "toolProgress"; id: string; chunk: string }
  /** The helper started by `subagent` call `id` made a tool call / finished a step. */
  | { type: "helperTool"; id: string; name: string; input: Record<string, unknown> }
  | { type: "helperStep"; id: string; usage: AgentUsage }
  /** A hook's message for the user: its `systemMessage`, a failure, or why a Stop hook sent the agent on.
   *  With `event` "DevCat": what DevCat itself told the agent (an empty or cut-off answer). */
  | { type: "hook"; event: string; message: string }
  /** The project's files were saved (`commit`) before the change event `at` of the log answers. */
  | { type: "checkpoint"; commit: string; at: number; label: string }
  /** The agent looked back over the chat (in the background) and saved these memory entries. */
  | { type: "reviewed"; saved: string[]; usage: AgentUsage }
  /** A message sent while the agent works: shown at once, read before its next step. */
  | { type: "queued"; text: string; attachments?: string[]; /** It made the running turn's mode stricter. */ policy?: AgentPolicy; /** Sent from this computer's window (not a phone or a chat app). */ here?: boolean }
  /** A queued message is now in the conversation, or (`blocked`) a hook refused it. */
  | { type: "userMessage"; text: string; blocked?: boolean }
  /** All of the chat's background commands: one started, ended or was taken off the list. */
  | { type: "shells"; shells: AgentShell[] }
  /** The user runs a command from the chat box (`!command`): the events of a call with this id follow. */
  | { type: "userCommand"; id: string; command: string }
  | { type: "userCommandEnd"; error: string | null }
  | { type: "turnEnd"; end: "answered" | "stepLimit" | "stopped" | "error"; error: string | null; usage: AgentUsage; title: string; elapsedMs: number; /** Sent while it worked, not read (it stopped or failed). */ unsent?: string[] };

/** To do (agents keep it with `todo_write`; src-tauri/src/todos). */
export type TodoGroup = "running" | "next" | "waiting_on_others" | "waiting_on_you" | "done";

export interface TodoItem {
  id: string;
  text: string;
  group: TodoGroup;
  waitingOn?: string | null;
  links?: string[];
  owner?: string | null;
  /** RFC 3339 */
  updatedAt: string;
}

export interface TodoList {
  key: string;
  place: MemoryPlace;
  label: string;
  updatedAt: string;
  items: TodoItem[];
}

export interface TodoSummary {
  key: string;
  place: MemoryPlace;
  label: string;
  updatedAt: string;
  /** Items not done. */
  open: number;
}

/** A change from the To do panel: tick done, move. */
export interface TodoChange {
  id: string;
  group?: TodoGroup;
}

/** An upload of a picture to GitHub that waits for the user's yes (`github_images.rs`). */
export interface GithubImageAsk {
  id: string;
  /** Who asks: "Claude Code", or "You". */
  by: string;
  file: string;
  size: number;
  repo: string;
  host: string;
  public: boolean;
  /** "Always upload to this repository" can be chosen: it's surely private. */
  always: boolean;
  number: number | null;
  title: string | null;
  branch: string;
  path: string;
  /** Whose token uploads it. */
  account: string;
}

/** A picture that went up without a question ("Always upload to this repository"). */
export interface GithubImageUploaded {
  id: string;
  by: string;
  host: string;
  repo: string;
  number: number | null;
  /** The same one was there already: nothing to remove. */
  existed: boolean;
}

/** A private repository whose pictures go up without a question. */
export interface GithubImageAlways { host: string; repo: string; id: number }

/** What "Copy as GitHub image link…" uploads: a file, or a review's last screenshot. */
export type GithubImageSource = { path: string; root?: string } | { review: string };
