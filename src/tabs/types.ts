import type { NodeKind, TableRef } from "../lib/types";
import type { RemoteCopy } from "../features/computers/api";

/** Every tab kind the workspace can show. Add new kinds here + in registry.tsx. */
export type TabSpec =
  | { type: "welcome" }
  | { type: "query"; connId: string; database?: string | null; schema?: string | null; initialSql?: string; savedQueryId?: string; autoRun?: "full" | "read-only" }
  | { type: "table-data"; connId: string; table: TableRef }
  | { type: "table-design"; connId: string; table?: TableRef | null; database?: string | null; schema?: string | null }
  | { type: "ddl"; connId: string; table: TableRef; kind: NodeKind }
  | { type: "redis"; connId: string; database?: string | null; key?: string | null }
  | { type: "mongo-collection"; connId: string; table: TableRef }
  | { type: "er-diagram"; connId: string; database?: string | null; schema?: string | null }
  | { type: "schema-compare"; sourceConnId?: string; targetConnId?: string }
  | { type: "data-transfer"; connId?: string; database?: string | null; schema?: string | null }
  | { type: "history" }
  | { type: "k8s"; connId: string }
  | { type: "rabbitmq"; connId: string }
  | { type: "docker"; connId: string }
  /** Network profile (VPN / SSH tunnel) details; profileId "" = new (kind preselected). */
  | { type: "network"; profileId: string; kind?: "ssh" | "openvpn" | "wireguard" | "k8s"; importPath?: string }
  /** AI workspace for a folder: Chat / Diff / Code Review. providerId = AI connection the chat runs
   *  (absent = Claude Code); sessionId resumes a past session, for another agent than Claude Code and
   *  DevCat Agent with its CLI's own arguments (`resume`). connId: a DevCat Agent chat
   *  opened from that connection, which it is about (see features/agent/connection.ts). */
  | { type: "claude"; cwd: string; sessionId?: string | null; resume?: string[] | null; view?: "chat" | "diff" | "review" | "trace"; providerId?: string | null; connId?: string | null;
      /** A ghost chat (DevCat Agent, in a window of its own): nothing of it is kept once it closes. */
      ghost?: boolean }
  /** Preview of a file (code, markdown, pdf, image, spreadsheet, …). blame = show git blame instead. */
  | { type: "file"; path: string; root?: string | null; blame?: boolean;
      /** A read-only copy of another computer's file (Computers): `path` is the copy here, `copyOf` says
       *  whose file it is. `fetchedAt` changes when it is fetched again (the tab loads it again). */
      copyOf?: RemoteCopy; fetchedAt?: number }
  /** Git repository: history graph / working-tree changes / branches / stashes.
   *  path = file-history filter, sha = commit to select in History (consumed once shown). */
  /** A shell in a folder (local or ssh://…), on its own tab. connId = its SSH session. */
  /** `program` / `args`: run that instead of a shell (a container's shell: `docker exec -it`). */
  | { type: "terminal"; cwd: string; connId?: string; program?: string; args?: string[];
      /** Shows a terminal that is already running (one a phone started) instead of starting one:
       *  its pty id. Closing the tab only stops showing it; the program keeps running (on another
       *  computer: see `computer`). */
      attach?: string;
      /** With `attach`: the terminal is this window's own (its page was loaded again after a crash,
       *  features/terminal/recover.ts), so the tab sizes it and closing the tab ends it. */
      own?: boolean;
      /** A terminal on another computer (Computers): its id. `cwd` is then a path there, `attach` a pty
       *  id there and `providerId` one of its AI connections that run in a terminal (any kind but DevCat Agent). Closing the
       *  tab ends the program there, after a question when it works or isn't this computer's own
       *  (features/computers/closing.ts); Detach, moving it to a window, or closing the window leaves it running. */
      computer?: string;
      /** With `computer` and `attach`: this computer started that terminal, and who did ("desktop",
       *  "phone:…", "computer:…"). Undefined: an older DevCat there didn't say. */
      mine?: boolean;
      origin?: string;
      /** The computer's name, for the tab's title and badge. */
      computerName?: string;
      providerId?: string | null;
      /** What the program is called (a coding agent's label, "Antigravity"), for messages. */
      agentLabel?: string;
      /** The agent's kind (a terminal on another computer), for what depends on it (Claude Code's Shift+Enter). */
      agentKind?: string }
  /** Files on an SSH host next to this computer's, copied both ways. connId = its SSH session. */
  | { type: "sftp"; cwd: string; connId?: string }
  /** Markdown note (see features/notes). */
  | { type: "note"; noteId: string }
  /** A room: documents, thread and agents shared with other people (see features/rooms). */
  | { type: "room"; roomId: string }
  /** The user's bots (see features/bots): a project's team chat (its Admin), or one bot. No botId: the
   *  project has none yet (first steps). `computer`: a paired computer's bot. */
  | { type: "bots"; projectId: string; botId?: string; computer?: string; view?: "chat" | "map" | "memory" | "setup";
      /** The group chat of a topic several bots work on (`computer` "" = this one). */
      topic?: { computer: string; id: string } }
  /** Jira / Trello / Linear boards whose tickets the agent works on (see features/tickets). */
  | { type: "tickets" }
  /** Page review: a web page or a local .html file, commented element by element (see features/review). */
  | { type: "review"; url?: string; path?: string;
      /** The tab of the agent session it's linked to from the start; `agentKnows`: that agent opened
       *  it itself, so it isn't told. */
      agentTab?: string; agentKnows?: boolean }
  | { type: "git"; repo: string; view?: GitView; path?: string | null; sha?: string | null };

export type GitView = "history" | "changes" | "branches" | "stashes";

export type Tab = TabSpec & {
  id: string;
  /** What the tab is called by what's in it: a chat's title, the program's terminal title, a file's
   *  name. Kept up to date underneath a name the user gave (`customTitle`). */
  title: string;
  /** A name the user gave the tab (Rename tab); shown instead of `title` while the tab is open. */
  customTitle?: string;
  /** dirty indicator (unsaved edits) */
  dirty?: boolean;
};

/** The folder (or file) a tab works in, for project focus mode; null = none. */
export function tabFolder(t: TabSpec): string | null {
  switch (t.type) {
    case "terminal":
      // a path on another computer is no folder of ours (no project, no recent folder)
      return t.computer ? null : t.cwd;
    case "claude":
    case "sftp":
      return t.cwd;
    case "file":
      return t.root ?? t.path;
    case "git":
      return t.repo;
    default:
      return null;
  }
}

/** Connection a tab belongs to (used by project focus mode); null = not tied to a connection. */
export function tabConnId(t: TabSpec): string | null {
  if ("connId" in t && t.connId) return t.connId;
  if (t.type === "schema-compare") return t.sourceConnId ?? t.targetConnId ?? null;
  return null;
}

/** What a tab is called on screen: the name the user gave it, else its own title. */
export const tabTitle = (t: Pick<Tab, "title" | "customTitle">): string => t.customTitle || t.title;
