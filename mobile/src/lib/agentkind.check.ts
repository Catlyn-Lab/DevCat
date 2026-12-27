// `pnpm mobile:check-kind`
import { agentKind, agentName, canChat, chatSession, imageInput, isAgentTerminal, stopAnswer, SECOND_ESC_MS } from "./agentkind.ts";

function eq(got: unknown, want: unknown, what: string) {
  if (JSON.stringify(got) !== JSON.stringify(want)) throw new Error(`${what}: ${JSON.stringify(got)} != ${JSON.stringify(want)}`);
}

const t = (program: string, agent = false, kind?: string) => ({ program, agent, agentKind: kind });

eq(agentKind(t("claude", true)), "claude", "Claude Code");
eq(agentKind(t("agy", false, "antigravity")), "antigravity", "the computer says");
eq(agentKind(t("agent", false, "cursor")), "cursor", "whatever its command is called");
eq(agentKind(t("agy")), "antigravity", "an older computer: by the program");
eq(agentKind(t("C:\\Tools\\Codex.CMD")), "codex", "a Windows path");
eq(agentKind(t("/usr/local/bin/opencode")), "opencode", "a path");

// Home lists agents, never plain shells
eq(
  [t("claude", true), t("agy", false, "antigravity"), t("codex"), t("zsh"), t("bash"), t("powershell.exe"), t("node"), t("toString"), t("constructor"), t("shell")].filter(isAgentTerminal).map((x) => x.program),
  ["claude", "agy", "codex"],
  "Home",
);

eq(agentName("antigravity"), "Antigravity", "its name");
eq(agentName("claude"), "Claude Code", "Claude Code's");
eq(agentName("custom"), "The agent", "a connection's own command");

const reads = ["antigravity"];
eq(canChat(t("claude", true), []), true, "Claude Code, on any computer");
eq(canChat(t("agy", false, "antigravity"), reads), true, "a kind the computer reads");
eq(canChat(t("codex", false, "codex"), reads), false, "one it doesn't");
eq(canChat(t("agy"), reads), false, "no kind from the computer");
eq(canChat(t("agy", false, "antigravity"), []), false, "an older computer");
eq(canChat(t("zsh"), reads), false, "a shell");
eq(canChat({ ...t("agy", false, "antigravity"), cwd: "ssh://devbox/srv/app" }, reads), false, "on an SSH host");
eq(canChat(undefined, reads), false, "no terminal yet");

// ---- the chat of a terminal that ends stays
let shown = chatSession({ session: null, status: false }, "started-on", false, false);
eq(shown.session, "started-on", "before any status");
shown = chatSession(shown, "now-on", true, false);
eq(shown.session, "now-on", "the status says");
// the status goes first: the list's session is an older one
shown = chatSession(shown, "started-on", false, false);
eq(shown.session, "now-on", "its status is gone: it ends");
shown = chatSession(shown, null, false, true);
eq(shown.session, "now-on", "ended");
eq(chatSession({ session: "s", status: false }, null, false, true).session, "s", "ended, no status ever");
eq(chatSession({ session: "s", status: true }, null, true, false).session, null, "`/new` in a terminal that's open: none");
eq(chatSession({ session: "s", status: true }, "t", true, false).session, "t", "another one");
eq(chatSession({ session: null, status: false }, "s", false, true).session, "s", "nothing shown yet, the terminal not listed yet");

// ---- "Stop the answer"
const stopping = async (kind: string | null, works: () => boolean) => {
  const sent: string[] = [];
  await stopAnswer(kind, async () => { sent.push("esc"); }, works, async (ms) => { sent.push(`wait ${ms}`); });
  return sent;
};
eq(await stopping("opencode", () => true), ["esc", `wait ${SECOND_ESC_MS}`, "esc"], "opencode: two presses of their own");
eq(await stopping("opencode", () => false), ["esc", `wait ${SECOND_ESC_MS}`], "its turn ended in between");
for (const kind of ["claude", "codex", "antigravity", null]) eq(await stopping(kind, () => true), ["esc"], `${kind}: one`);

// ---- an added image
const paste = (p: string) => `\x1b[200~${p}\x1b[201~`;
eq(imageInput("claude", "/t/a b.png"), { data: paste("/t/a b.png"), image: true }, "Claude Code, as before");
for (const kind of ["antigravity", "codex", "opencode"]) {
  eq(imageInput(kind, "/t/a.png"), { data: paste("/t/a.png"), image: true }, `${kind}: pasted`);
  eq(imageInput(kind, "C:\\Users\\A B\\a.png").data, paste('"C:\\Users\\A B\\a.png"'), `${kind}: a space`);
}
eq(imageInput("codex", "/t/a.png", "ssh://devbox/srv"), { data: "/t/a.png ", image: false }, "not on an SSH host");
for (const kind of ["gemini", "custom", null]) eq(imageInput(kind, "/t/a b.png"), { data: '"/t/a b.png" ', image: false }, `${kind}: its path is typed`);

console.log("agentkind: ok");
