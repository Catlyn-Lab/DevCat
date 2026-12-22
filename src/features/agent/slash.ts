// The DevCat Agent chat's slash commands: DevCat's own (what the chat's window does by itself, and
// two that are messages), then the folder's commands and skills. No Tauri here: checked by
// `pnpm check:agent`.

export type SlashCommand = {
  name: string;
  description: string;
  argumentHint: string;
  skill: boolean;
  /** DevCat's own. */
  own?: OwnCommand;
  /** The user's, of a name DevCat has a command for too: theirs runs. */
  replaces?: boolean;
};
export type OwnCommand = {
  name: string;
  description: string;
  argumentHint: string;
  /** `window`: the chat does it, nothing is sent. `message`: sent as a message (the backend adds what it asks for). */
  kind: "window" | "message";
  /** Can't be done while the agent works. */
  idle?: boolean;
  /** Not in a ghost chat, because it: … */
  notGhost?: string;
};

const NO_FOLDER = "has no project folder";
export const OWN: OwnCommand[] = [
  { name: "clear", description: "Start a new chat in this tab (this one stays in Sessions)", argumentHint: "", kind: "window", idle: true },
  { name: "compact", description: "Summarize the conversation now, to free the context window", argumentHint: "[what to keep]", kind: "message", idle: true },
  { name: "model", description: "Pick the model for the next messages", argumentHint: "[name]", kind: "window" },
  { name: "resume", description: "Go on with an earlier chat of this folder", argumentHint: "", kind: "window", idle: true, notGhost: "keeps no history" },
  { name: "rewind", description: "Go back to one of your messages", argumentHint: "", kind: "window", idle: true },
  { name: "context", description: "See what fills the context window", argumentHint: "", kind: "window" },
  { name: "cost", description: "Tokens and estimated cost of this chat", argumentHint: "", kind: "window" },
  { name: "permissions", description: "See and change what runs without asking, always asks or never runs", argumentHint: "", kind: "window" },
  { name: "init", description: "Write or update AGENTS.md, the project's notes for coding agents", argumentHint: "", kind: "message", notGhost: NO_FOLDER },
  { name: "review", description: "Review the uncommitted changes", argumentHint: "[what to look at]", kind: "message", notGhost: NO_FOLDER },
  { name: "memory", description: "Open the memory your coding agents share", argumentHint: "", kind: "window", notGhost: "has no memory" },
  { name: "help", description: "List the commands and keyboard shortcuts", argumentHint: "", kind: "window" },
];

/** Every command of a chat: DevCat's own first (the user's in the place of one with the same name),
 *  then the folder's commands and skills. */
export function allCommands(folder: Omit<SlashCommand, "own" | "replaces">[], ghost: boolean): SlashCommand[] {
  const theirs = new Map(folder.map((c) => [c.name, c]));
  const own = OWN.filter((c) => theirs.has(c.name) || !(ghost && c.notGhost)).map((c): SlashCommand => {
    const t = theirs.get(c.name);
    return t ? { ...t, replaces: true } : { name: c.name, description: ghost && c.name === "clear" ? "Start over: this ghost chat is deleted" : c.description, argumentHint: c.argumentHint, skill: false, own: c };
  });
  return [...own, ...folder.filter((c) => !OWN.some((o) => o.name === c.name))];
}

/** What a message that may be a command does: `send` it, `run` one in the window, or `refuse` it
 *  (the text stays in the chat box). */
export function whatToDo(text: string, commands: SlashCommand[], chat: { busy: boolean; ghost: boolean }): { send: true } | { run: string; args: string } | { refuse: string } {
  const m = /^\s*\/(\S+)(?:\s+([^]*))?$/.exec(text);
  const own = m && OWN.find((c) => c.name === m[1]);
  // (the user's own command of that name is a message)
  if (!m || !own || commands.some((c) => c.name === own.name && !c.own)) return { send: true };
  const args = (m[2] ?? "").trim();
  if (chat.ghost && own.notGhost) return { refuse: `/${own.name} isn't there in a ghost chat: it ${own.notGhost}.` };
  if (chat.busy && own.idle) return { refuse: `/${own.name} can't run while the agent works. Stop it (Esc) or wait until it's done.` };
  if (own.kind === "message") return { send: true };
  if (args && !own.argumentHint) return { refuse: `/${own.name} takes nothing after it.` };
  return { run: own.name, args };
}

/** The model `/model <typed>` means: its id, or the only one whose id has what was typed in it. */
export function findModel(typed: string, ids: string[]): string | null {
  const t = typed.toLowerCase();
  const exact = ids.find((id) => id.toLowerCase() === t);
  if (exact) return exact;
  const some = ids.filter((id) => id.toLowerCase().includes(t));
  return some.length === 1 ? some[0] : null;
}
