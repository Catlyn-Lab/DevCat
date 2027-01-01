// Dev only (`pnpm mobile:mock`): the mobile UI in a normal browser with made-up data and no
// computer, for designing screens and taking screenshots. Stands in for @tauri-apps/* like
// bridge.ts; commands the desktop demo knows (connections, VPNs, DevCat Agent chats) come from
// src/dev/demo.ts, the phone's own ones (agents, terminals, sessions, files) from here.
// `?screen=<route>` opens a screen straight away (see App.tsx `mockStart`). Nothing here is real.
import { demoInvoke } from "../../../src/dev/demo";
import { demoBots } from "../../../src/dev/demoBots";

const MACHINE = "mock-macbook";
const NOW = Date.now();
const HOME = "/Users/ava";
const P = (n: string) => `${HOME}/Projects/${n}`;

type Handler = (e: { event: string; payload: unknown }) => void;
const handlers = new Map<string, Set<Handler>>();
function emit(event: string, payload: unknown) {
  handlers.get(event)?.forEach((h) => h({ event, payload }));
}
const fromComputer = (event: string, payload: unknown) => emit("m-event", { id: MACHINE, event, payload });

const terminals = [
  { id: "T1", cwd: P("storefront"), program: "claude", agent: true, origin: "phone:Mock phone", startedAt: NOW - 40 * 60_000, cols: 60, rows: 30 },
  { id: "T2", cwd: P("api-gateway"), program: "claude", agent: true, origin: "phone:Pixel 9", startedAt: NOW - 12 * 60_000, cols: 60, rows: 30 },
  { id: "T3", cwd: P("ui"), program: "claude", agent: true, origin: "desktop", startedAt: NOW - 3 * 3_600_000, cols: 60, rows: 30 },
  { id: "T4", cwd: P("api-gateway"), program: "zsh", agent: false, origin: "desktop", startedAt: NOW - 5 * 3_600_000, cols: 60, rows: 30 },
  { id: "T5", cwd: P("storefront"), program: "codex", agent: false, origin: "phone:Mock phone", startedAt: NOW - 4 * 3_600_000, cols: 60, rows: 30 },
  // a wide window on the computer, with a question that has descriptions
  { id: "T6", cwd: P("storefront"), program: "claude", agent: true, origin: "desktop", startedAt: NOW - 30 * 60_000, cols: 190, rows: 40 },
];
const statuses = [
  { ptyId: "T1", cwd: P("storefront"), sessionId: "s1", status: "waiting", since: NOW - 60_000, message: "Claude needs your permission to use Bash" },
  { ptyId: "T2", cwd: P("api-gateway"), sessionId: "s2", status: "working", since: NOW - 2 * 60_000 - 14_000 },
  { ptyId: "T3", cwd: P("ui"), status: "idle", since: NOW - 7 * 60_000, lastTurnMs: 192_000 },
  { ptyId: "T6", cwd: P("storefront"), sessionId: "s3", status: "waiting", since: NOW - 20_000, message: "Claude has a question" },
];
// An Antigravity terminal, which asks before a command. `?oldhost`: a DevCat that sends neither its
// kind nor its status. `?trust`: its first screen, a list without numbers.
const OLD = new URLSearchParams(location.search).has("oldhost");
const TRUST = new URLSearchParams(location.search).has("trust");
terminals.push({ id: "T7", cwd: P("storefront"), program: "agy", agent: false, ...(OLD ? {} : { agentKind: "antigravity", session: TRUST ? undefined : "a1" }), origin: "desktop", startedAt: NOW - 8 * 60_000, cols: 60, rows: 30 });
const agyStatus = { ptyId: "T7", cwd: P("storefront"), sessionId: TRUST ? "" : "a1", status: "waiting", since: NOW - 15_000, message: TRUST ? "Antigravity asks for your permission" : "Approve Bash: npm run build" };
if (!OLD) statuses.push(agyStatus);
// Codex (T5) and opencode (T8), each asking before a command. `?oq`: opencode asks a question.
const OQ = new URLSearchParams(location.search).has("oq");
if (!OLD) Object.assign(terminals.find((t) => t.id === "T5")!, { agentKind: "codex", session: "c1" });
terminals.push({ id: "T8", cwd: P("storefront"), program: "opencode", agent: false, ...(OLD ? {} : { agentKind: "opencode", session: "o1" }), origin: "desktop", startedAt: NOW - 6 * 60_000, cols: 80, rows: 30 });
const codexStatus = { ptyId: "T5", cwd: P("storefront"), sessionId: "c1", status: "waiting", since: NOW - 12_000, message: "Codex asks for your permission" };
const ocStatus = { ptyId: "T8", cwd: P("storefront"), sessionId: "o1", status: "waiting", since: NOW - 9_000, message: OQ ? "opencode has a question" : "Approve bash: npm run build" };
if (!OLD) statuses.push(codexStatus, ocStatus);
const chats = [
  { sessionId: "demo-chat", cwd: P("storefront"), title: "Refunds in the last 30 days", providerId: "devcat-agent", providerName: "DevCat Agent", origin: "desktop", busy: false, waiting: null, since: NOW - 2 * 60_000 },
];

const HISTORY = Array.from({ length: 80 }, (_, i) => `  earlier output line ${i + 1}\r\n`).join("");
const SCREEN = [
  HISTORY,
  "\x1b[1m✻ Welcome to Claude Code!\x1b[0m\r\n\r\n",
  "\x1b[2m> \x1b[0mRun the checkout tests and fix what fails\r\n\r\n",
  "⏺ I'll run the test suite first.\r\n\r\n",
  "⏺ \x1b[1mBash\x1b[0m(npm test -- checkout)\r\n",
  "\r\n╭──────────────────────────────────────────╮\r\n",
  "│ Bash command                              │\r\n│   npm test -- checkout                    │\r\n│                                           │\r\n",
  "│ Do you want to proceed?                   │\r\n",
  "│ ❯ 1. Yes                                  │\r\n",
  "│   2. Yes, and don't ask again for npm     │\r\n",
  "│   3. No, and tell Claude what to do       │\r\n",
  "╰──────────────────────────────────────────╯\r\n",
].join("");

const RULE = "─".repeat(190);
const QUESTION = [
  HISTORY, "⏺ There are two ways to keep the cart between visits.\r\n", RULE, "\r\n←  ☐ Storage  ☐ Tests  ✔ Submit  →\r\n\r\n",
  "\x1b[1mWhere should the cart be kept for visitors who aren't signed in?\x1b[0m\r\n\r\n",
  "\x1b[36m❯ 1. In the browser (Recommended)\x1b[0m\r\n     No server changes. The cart is lost when the visitor clears their browser or changes device.\r\n",
  "  2. On the server\r\n     A guest cart in the database, found again by a cookie. Needs a migration and a clean-up job.\r\n",
  "  3. Type something.\r\n", RULE, "\r\n  4. Chat about this\r\n\r\nEnter to select · Tab/Arrow keys to navigate · Esc to cancel\r\n",
].join("");
const BOX = ["─".repeat(58), "\r\n❯ \r\n", "─".repeat(58), "\r\n  ⏵⏵ accept edits on · esc to interrupt\r\n"].join("");
const WORKING = [
  HISTORY, "❯ Add Apple Pay to the payment sheet and run the tests\r\n\r\n",
  "⏺ The button is in. Now the gateway tests.\r\n\r\n",
  "⏺ Running the gateway tests · 3m 12s…\r\n",
  "  ⎿  $ npm run test:gateway (3m 12s · 41 lines)\r\n",
  "     ✓ charges a new card (1.2s)\r\n     ✓ refunds a captured payment (2.1s)\r\n",
  "     ✓ rejects an expired card (0.4s)\r\n     waiting for the sandbox to answer: 3-D Secure\r\n",
  "     (ctrl+b twice to run in background)\r\n\r\n",
  "\x1b[33m✶ Testing the gateway… (3m 20s · ↓ 4.2k tokens)\x1b[0m\r\n\r\n", BOX,
].join("");
// Antigravity's screens, laid out as `agy` draws them (made-up words)
const AGY_RULE = "─".repeat(58);
const AGY_ASK = [
  "> Add a dark mode switch to the cart page\r\n\r\n  I added the switch. Now the build.\r\n\r\n",
  "Command\r\n", AGY_RULE, "\r\n\r\nRequesting permission for:\r\n   npm run build\r\n\r\nRun this command?\r\n",
  "> 1. Yes, run command\r\n  2. Yes, and always allow in this conversation for commands\r\n     that start with 'npm'\r\n  3. No, cancel\r\n\r\n",
  "  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command\r\nesc to cancel\r\n",
].join("");
const AGY_TRUST = "Do you trust the contents of this folder?\r\n\r\n~/Projects/storefront\r\n\r\n> Yes, I trust this folder\r\n  No, exit\r\n\r\n  ↑/↓ Navigate · enter Confirm\r\n";
const agyBox = (top: string) => ["\x1b[2J\x1b[H", top, "\r\n\r\n", AGY_RULE, "\r\n> \r\n", AGY_RULE, "\r\nesc to cancel\r\n"].join("");
const agySaid = (content: unknown[]) => ({ type: "assistant", timestamp: new Date().toISOString(), message: { role: "assistant", content } });
const agyResult = (id: string, content = "", is_error = false) => ({ type: "user", timestamp: new Date().toISOString(), message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content, is_error }] } });
// as `ai_transcript` sends it: Claude Code's entry shape
const agyEntries: unknown[] = [
  { type: "user", isPlain: true, message: { role: "user", content: [{ type: "text", text: "Add a dark mode switch to the cart page" }] } },
  agySaid([{ type: "thinking", thinking: "The theme lives in a context. The switch goes in the header." }, { type: "text", text: "I'll read the cart page first." }, { type: "tool_use", id: "agy-1", name: "Read", input: { file_path: `${P("storefront")}/src/checkout/Cart.tsx` } }]),
  agyResult("agy-1"),
  agySaid([{ type: "tool_use", id: "agy-3", name: "Edit", input: { file_path: `${P("storefront")}/src/checkout/Cart.tsx`, old_string: "<header>", new_string: "<header>\n  <ThemeSwitch />" } }]),
  agyResult("agy-3"),
  agySaid([{ type: "text", text: "I added the **switch**. Now the build." }, { type: "tool_use", id: "agy-5", name: "Bash", input: { command: "npm run build", description: "Build the app" } }]),
];
/** A key typed into the Antigravity terminal: an answer to its menu goes on with the turn. */
function agyKeys(data: string) {
  if (agyStatus.status !== "waiting" || !/^([123]|\r|\x1b.*)$/.test(data)) return;
  const set = (status: string) => { Object.assign(agyStatus, { status, message: undefined, since: Date.now() }); fromComputer("agent-status", { ...agyStatus }); };
  const no = data === "3" || data === "\x1b";
  setTimeout(() => {
    set("working");
    print("T7", agyBox("⣽ Generating..."));
  }, 100);
  setTimeout(() => {
    agyEntries.push(agyResult("agy-5", no ? "Canceled" : "", no), agySaid([{ type: "text", text: no ? "I did not run the build." : "The build passes. The switch is in the cart's header." }]));
    set("idle");
    print("T7", agyBox("  Done."));
  }, 2500);
}

// Codex's screens, laid out as `codex` draws them (made-up words)
const CODEX_ASK = [
  "\x1b[2J\x1b[H› Add a dark mode switch to the cart page\r\n\r\n• I added the switch. Now the build.\r\n\r\n    ▸ Running npm run build\r\n\r\n\r\n",
  "  Would you like to run the following command?\r\n\r\n  Environment: local\r\n\r\n  Reason: May I write the build output?\r\n\r\n  $ npm run build\r\n\r\n\r\n",
  "› 1. Yes, proceed (y)\r\n  2. Yes, and don't ask again for commands that start with\r\n     `npm` (p)\r\n  3. No, and tell Codex what to do differently (esc)\r\n\r\n  Press enter to confirm or esc to cancel\r\n",
].join("");
const codexBox = (top: string) => ["\x1b[2J\x1b[H", top, "\r\n\r\n", AGY_RULE, "\r\n› Ask Codex to do anything\r\n", AGY_RULE, "\r\n  GPT · ~/Projects/storefront\r\n"].join("");
// opencode's, with its colors: which button is selected only the background says
const OC_PLAIN = "\x1b[38;2;238;238;238;48;2;30;30;30m";
const OC_MARK = "\x1b[38;2;10;10;10;48;2;245;167;66m";
const OC_OFF = "\x1b[0m";
const OC_BUTTONS = ["Allow once", "Allow always", "Reject"];
let ocSelected = 0;
const ocRow = (text = "") => `  ┃${OC_PLAIN}  ${text.padEnd(70)}${OC_OFF}\r\n`;
const ocAsk = () => {
  const buttons = OC_BUTTONS.map((b, i) => `${i === ocSelected ? OC_MARK : OC_PLAIN} ${b} ${OC_PLAIN} `).join("");
  return ["\x1b[2J\x1b[H     $ npm run build\r\n\r\n", ocRow(), ocRow("△ Permission required"), ocRow("  # Shell command"), ocRow(), ocRow("$ npm run build"), ocRow(),
    `  ┃${OC_PLAIN}  ${buttons}${OC_OFF}\r\n`, ocRow(), ocRow("ctrl+f fullscreen  ⇆ select  enter confirm"), ocRow()].join("");
};
const OC_QUESTION = ["\x1b[2J\x1b[H     → Asked 1 question\r\n  ▣  Build\r\n", ocRow(), ocRow("Where should the theme be kept?"), ocRow(), ocRow("1. In the browser"), ocRow("   It stays on this device"), ocRow("2. In the account"), ocRow("   It follows the user"),
  ocRow("3. Type your own answer"), ocRow(), ocRow("↑↓ select  enter submit  esc dismiss"), ocRow()].join("");
const ocBox = (top: string) => `\x1b[2J\x1b[H${top}\r\n\r\n${ocRow()}${ocRow("Ask anything...")}  ╹▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀▀\r\n`;
/** The same turn as `ai_transcript` sends it for both. */
const turnOf = (p: string): unknown[] => [
  { type: "user", isPlain: true, message: { role: "user", content: [{ type: "text", text: "Add a dark mode switch to the cart page" }] } },
  agySaid([{ type: "text", text: "I'll read the cart page first." }]),
  agySaid([{ type: "tool_use", id: `${p}-1`, name: "Edit", input: { file_path: `${P("storefront")}/src/checkout/Cart.tsx`, old_string: "<header>", new_string: "<header>\n  <ThemeSwitch />" } }]),
  agyResult(`${p}-1`),
  agySaid([{ type: "text", text: "I added the **switch**. Now the build." }]),
  agySaid([{ type: "tool_use", id: `${p}-2`, name: "Bash", input: { command: "npm run build", description: "Build the app" } }]),
];
const transcripts: Record<string, unknown[]> = { codex: turnOf("cx"), opencode: turnOf("oc") };
/** An answer to the menu goes on with the turn. */
function answered(kind: "codex" | "opencode", no: boolean) {
  const [id, status, box, done] = kind === "codex" ? ["T5", codexStatus, codexBox, "cx-2"] as const : ["T8", ocStatus, ocBox, "oc-2"] as const;
  const set = (to: string) => { Object.assign(status, { status: to, message: undefined, since: Date.now() }); fromComputer("agent-status", { ...status }); };
  setTimeout(() => { set("working"); print(id, box("  Working...")); }, 100);
  setTimeout(() => {
    transcripts[kind].push(agyResult(done, no ? "aborted by user" : "", no), agySaid([{ type: "text", text: no ? "I did not run the build." : "The build passes. The switch is in the cart's header." }]));
    set("idle");
    print(id, box("  Done."));
  }, 2500);
}
function codexKeys(data: string) {
  if (codexStatus.status === "waiting" && /^([123]|\x1b)$/.test(data)) answered("codex", data === "3" || data === "\x1b");
}
function ocKeys(data: string) {
  if (ocStatus.status !== "waiting") return;
  if (OQ) {
    if (/^([12]|\x1b)$/.test(data)) answered("opencode", data === "\x1b");
    return;
  }
  if (data === "\x1b") return answered("opencode", true);
  if (data === "\r") return answered("opencode", OC_BUTTONS[ocSelected] === "Reject");
  const moves = data.match(/\x1b\[[CD]/g);
  if (!moves) return;
  for (const m of moves) ocSelected = (ocSelected + (m.endsWith("C") ? 1 : OC_BUTTONS.length - 1)) % OC_BUTTONS.length;
  print("T8", ocAsk());
}

// the transcript of that session (T2): its last command still runs
const at = (ms: number) => new Date(NOW - ms).toISOString();
const working: unknown[] = [
  ...Array.from({ length: 8 }, (_, i) => [
    { type: "user", timestamp: at(900_000 - i * 60_000), message: { role: "user", content: `Check payment method ${i + 1}` } },
    { type: "assistant", timestamp: at(870_000 - i * 60_000), message: { role: "assistant", content: [{ type: "text", text: `Method ${i + 1} charges and refunds as it should.` }] } },
  ]).flat(),
  { type: "user", timestamp: at(260_000), message: { role: "user", content: "Add Apple Pay to the payment sheet and run the tests" } },
  { type: "assistant", timestamp: at(230_000), message: { role: "assistant", content: [{ type: "tool_use", id: "w-edit", name: "Edit", input: { file_path: `${P("api-gateway")}/src/pay/Sheet.tsx`, old_string: "<CardButton />", new_string: "<CardButton />\n<ApplePayButton />" } }] } },
  { type: "user", timestamp: at(229_000), message: { role: "user", content: [{ type: "tool_result", tool_use_id: "w-edit", content: "" }] } },
  ...([["w-agent-done", "Find every place that reads the card token"], ["w-agent-stop", "Try Google Pay as well"], ["w-agent-run", "Check how the sandbox answers 3-D Secure"]].flatMap(([id, description]) => [
    { type: "assistant", timestamp: at(225_000), message: { role: "assistant", content: [{ type: "tool_use", id, name: "Agent", input: { description, prompt: `${description}. Report what you find.`, run_in_background: true } }] } },
    { type: "user", timestamp: at(224_000), message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: "" }] } },
  ])),
  { type: "assistant", timestamp: at(200_000), message: { role: "assistant", content: [{ type: "text", text: "The button is in. Now the gateway tests." }] } },
  { type: "assistant", timestamp: at(192_000), message: { role: "assistant", content: [{ type: "tool_use", id: "w-bash", name: "Bash", input: { command: "npm run test:gateway", description: "Running the gateway tests" } }] } },
];
// that session's sub-agents (`claude_subagents`): one runs, one finished, one was stopped
let line = 0;
const own = (type: "user" | "assistant", ms: number, content: unknown, first = false) =>
  ({ type, uuid: `l${++line}`, parentUuid: first ? null : `l${line - 1}`, isSidechain: true, timestamp: at(ms), message: { id: `sm${line}`, role: type, content } });
const step = (id: string, ms: number, name: string, input: Record<string, unknown>, done = true) => [
  own("assistant", ms, [{ type: "tool_use", id, name, input }]),
  ...(done ? [own("user", ms - 1_000, [{ type: "tool_result", tool_use_id: id, content: "" }])] : []),
];
const task = (text: string, ms: number) => own("user", ms, text, true);
const said = (text: string, ms: number) => own("assistant", ms, [{ type: "text", text }]);
const RUN_TASK = "Check how the payment sandbox answers a card that needs 3-D Secure.\n\n1. Start a charge with the test card 4000 0000 0000 3220.\n2. Follow the redirect and record each status the gateway returns.\n3. Compare them with what `src/pay/status.ts` handles.\n\nReport the statuses it does not handle, with the file and the line. Change nothing.";
const DONE_TASK = "Find every place that reads the card token, and say which of them log it.";
const STOP_TASK = "Try Google Pay as well: add the button next to Apple Pay.";
const subagents = [
  {
    id: "a5c0run", agentType: "general-purpose", description: "Check how the sandbox answers 3-D Secure", model: "claude-sonnet-5-6", toolUseId: "w-agent-run", finished: false, stopped: false, startedMs: NOW - 224_000, writtenMs: NOW - 4_000, prompt: RUN_TASK,
    entries: [task(RUN_TASK, 224_000), said("I'll start a charge with the 3-D Secure card and follow it.", 220_000),
      ...step("r1", 215_000, "Read", { file_path: `${P("api-gateway")}/src/pay/status.ts` }), ...step("r2", 40_000, "Bash", { command: "npm run sandbox:charge -- --card 3220", description: "Charge the 3-D Secure card" }, false)],
  },
  {
    id: "a91dfin", agentType: "Explore", description: "Find every place that reads the card token", model: "claude-haiku-5-5", toolUseId: "w-agent-done", finished: true, stopped: false, startedMs: NOW - 225_000, writtenMs: NOW - 150_000, prompt: DONE_TASK,
    // longer than a page: "Show earlier messages"
    entries: [task(DONE_TASK, 225_000), ...Array.from({ length: 170 }, (_, i) => step(`g${i}`, 220_000 - i * 400, "Grep", { pattern: `cardToken${i}` })).flat(),
      ...step("hand", 150_000, "SubagentHandback", { message: "Three places read the card token. **One logs it**:\n\n- `src/pay/charge.ts:41` writes the whole request to the log\n- `src/pay/refund.ts:18` and `src/pay/vault.ts:77` do not log it" })],
  },
  {
    id: "a3e7stp", agentType: "general-purpose", description: "Try Google Pay as well, in the same sheet, with the button next to Apple Pay and the same amount and currency", model: "claude-sonnet-5-6", toolUseId: "w-agent-stop", finished: false, stopped: true, startedMs: NOW - 224_500, writtenMs: NOW - 180_000, prompt: STOP_TASK,
    entries: [task(STOP_TASK, 224_500), said("Looking at the payment sheet first.", 215_000), ...step("s1", 200_000, "Read", { file_path: `${P("api-gateway")}/src/pay/Sheet.tsx` }),
      ...step("s2", 182_000, "Bash", { command: "npm install @google-pay/button-react" }, false), own("user", 180_000, [{ type: "text", text: "[Request interrupted by user for tool use]" }])],
  },
];
/** The running sub-agent does one more step. From the console: `__mock.agentStep()`; `__mock.agentDone()`. */
function agentStep(text = "The gateway returned `requires_action`. Following the redirect.") {
  const a = subagents[0];
  a.entries.push(own("user", 0, [{ type: "tool_result", tool_use_id: "r2", content: "" }]), own("assistant", 0, [{ type: "text", text }]));
  for (const e of a.entries.slice(-2) as { timestamp: string }[]) e.timestamp = new Date().toISOString();
  a.writtenMs = Date.now();
}
function agentDone() {
  agentStep("Done: `requires_action` and `processing` are not handled.");
  subagents[0].finished = true;
}

/** The turn of T2 ends: what Claude Code writes, prints and reports. From the console: `__mock.finish()`. */
function finish() {
  const now = new Date().toISOString();
  working.push(
    { type: "user", timestamp: now, message: { role: "user", content: [{ type: "tool_result", tool_use_id: "w-bash", content: "" }] } },
    { type: "assistant", timestamp: now, message: { role: "assistant", content: [{ type: "text", text: "All 41 tests pass, with Apple Pay in the payment sheet." }] } },
  );
  print("T2", "\x1b[2J\x1b[H⏺ All 41 tests pass, with Apple Pay in the payment sheet.\r\n\r\n✻ Cooked for 3m 41s\r\n\r\n" + BOX);
  fromComputer("agent-status", { ptyId: "T2", cwd: P("api-gateway"), sessionId: "s2", status: "idle", since: Date.now() });
}
function print(id: string, text: string) {
  fromComputer("pty-output", { id, data: btoa(unescape(encodeURIComponent(text))) });
}

const projects = ["storefront", "api-gateway", "ui", "payments-worker"].map((n, i) => ({ cwd: P(n), sessionCount: 14 - i * 3, lastActive: new Date(NOW - i * 3_600_000).toISOString() }));

// a Claude Code chat this phone started, waiting for an OK
const PENDING = { R1: { subtype: "can_use_tool", tool_name: "Bash", tool_use_id: "toolu_1", input: { command: "npm test -- checkout", description: "Run the checkout tests" } } };
const claudeRun = { runId: "run-1", sessionId: "s1", cwd: P("payments-worker"), providerId: "", title: "Run the checkout tests and fix what fails", busy: true, waiting: "Allow Bash? npm test -- checkout" as string | null, since: NOW - 3 * 60_000, mine: true, startedAt: NOW - 3 * 60_000 };
const runInfo = { sessionId: claudeRun.sessionId, cwd: claudeRun.cwd, model: "claude-sonnet", permissionMode: "default", busy: true, pendingPermissions: PENDING as Record<string, unknown>, startedAt: NOW - 3 * 60_000 };
// `?run=live`: a phone's chat on session s9, whose turn is over while its sub-agents run on.
// `?run=none`: that session without a Claude Code (the next message starts one). Either has T2's sub-agents.
const RUN = new URLSearchParams(location.search).get("run");
let chatRun = true;
if (RUN) {
  Object.assign(claudeRun, { sessionId: "s9", cwd: P("api-gateway"), title: "Add Apple Pay to the payment sheet", busy: false, waiting: null, startedAt: NOW - 10 * 60_000 });
  Object.assign(runInfo, { sessionId: "s9", cwd: claudeRun.cwd, busy: false, pendingPermissions: {}, startedAt: NOW - 10 * 60_000 });
  chatRun = RUN === "live";
}
// `?many=1000`: the running sub-agent's transcript is that long. `?moving`: it writes all the time.
const MANY = Number(new URLSearchParams(location.search).get("many") ?? 0);
const MOVING = new URLSearchParams(location.search).has("moving");

/** From the browser's console: `__mock.fail.add("agent_approve")` makes a call fail,
 *  `__mock.conn("offline")` drops the computer. */
const fail = new Set<string>();
const calls: string[] = [];
if (MANY) {
  const a = subagents[0];
  for (let i = 0; a.entries.length < MANY - 3; i++) {
    a.entries.splice(2, 0, said(`Step ${i}: the gateway answered **${i}** charges; \`status.ts\` handles them.\n\n- one\n- two`, 219_000), ...step(`m${i}`, 218_000, "Read", { file_path: `${P("api-gateway")}/src/pay/s${i}.ts` }));
  }
}
(window as unknown as { __mock: unknown }).__mock = { fail, calls, agentStep, agentDone, subagents, conn: (state: string) => emit("m-conn", { id: MACHINE, state }), event: fromComputer, finish, print, working };

function files(dir: string) {
  const f = (name: string, isDir: boolean, size = 0, git: string | null = null) => ({ name, path: `${dir}/${name}`, isDir, size, modified: new Date(NOW - 3_600_000).toISOString(), git, ignored: false });
  return [f("src", true), f("tests", true), f("README.md", false, 2_310), f("package.json", false, 1_204, "modified"), f("tsconfig.json", false, 512)];
}

const PATCH = [
  "diff --git a/src/checkout/Cart.tsx b/src/checkout/Cart.tsx", "index 1f2..9ab 100644", "--- a/src/checkout/Cart.tsx", "+++ b/src/checkout/Cart.tsx",
  "@@ -12,7 +12,8 @@ export function Cart({ items }: Props) {", "   const { currency } = useStore();", "-  const total = sum(items);", "+  const total = useMemo(() => sum(items), [items]);", "+  const shipping = useShipping(items, { cache: true });", "   return (", "     <section className=\"cart\">", "-      <Total value={total} currency={currency} />", "+      <Total value={total + shipping} currency={currency} aria-live=\"polite\" data-testid=\"cart-total-with-shipping\" />", "     </section>", "",
].join("\n");
const repo = {
  root: P("storefront"), branch: "fix/checkout", head: "4be1c02".padEnd(40, "0"), operation: null, total: 5,
  files: [
    { path: "src/checkout/Cart.tsx", oldPath: null, kind: "modified", additions: 3, deletions: 2 },
    { path: "src/checkout/useShipping.ts", oldPath: null, kind: "new", additions: null, deletions: null },
    { path: "src/lib/money.ts", oldPath: "src/lib/currency.ts", kind: "renamed", additions: 1, deletions: 1 },
    { path: "tests/cart.old.test.tsx", oldPath: null, kind: "deleted", additions: 0, deletions: 48 },
    { path: "public/logo.png", oldPath: null, kind: "modified", additions: null, deletions: null },
  ],
  push: { remote: "origin", branch: "fix/checkout", exists: false, ahead: 1, behind: 0, commits: [{ short: "4be1c02", subject: "Cache the shipping quote per cart" }] },
};
function gitCall(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case "git_repos": return [{ path: P("storefront"), name: "storefront", rel: "storefront", branch: repo.branch, changes: repo.total, ahead: 1 }, { path: P("ui"), name: "ui", rel: "ui", branch: "main", changes: 0, ahead: 0 }];
    case "git_state": return args.cwd === HOME || args.cwd === P("api-gateway") ? null : { ...structuredClone(repo), files: repo.files.map((f) => ({ ...f, seen: `1-${f.path.length}` })) };
    case "git_file_diff": return { text: args.path === "public/logo.png" ? "Binary files a/public/logo.png and b/public/logo.png differ\n" : PATCH, cut: false };
    case "git_commit":
      repo.files = repo.files.filter((f) => !(args.files as { path: string }[]).some((x) => x.path === f.path));
      repo.total = repo.files.length;
      repo.push.ahead++;
      repo.push.commits.unshift({ short: "77aa012", subject: String(args.message).split("\n")[0] });
      return (repo.head = "77aa012".padEnd(40, "0"));
    default:
      Object.assign(repo.push, { ahead: 0, exists: true, commits: [] });
      return "";
  }
}

function phone(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case "agents": return { terminals, agents: statuses, chats, claude: chatRun ? [claudeRun] : [], ...(OLD ? {} : { transcripts: ["antigravity", "codex", "opencode"] }) };
    case "ai_transcript": {
      const from = Number(args.from ?? 0);
      const entries = transcripts[String(args.kind)] ?? agyEntries;
      return { total: entries.length, entries: structuredClone(entries.slice(from)) };
    }
    case "git_repos": case "git_state": case "git_file_diff": case "git_commit": case "git_push": return gitCall(cmd, args);
    case "claude_runs": return chatRun ? [{ runId: claudeRun.runId, mine: true, info: runInfo }] : [];
    case "claude_attach": case "claude_run_info": return structuredClone(runInfo);
    case "claude_start": {
      chatRun = true;
      Object.assign(claudeRun, { runId: "run-2", startedAt: Date.now() });
      Object.assign(runInfo, { startedAt: claudeRun.startedAt });
      return { runId: claudeRun.runId, info: structuredClone(runInfo) };
    }
    case "claude_send":
      // as the computer does (remote/claude_chat.rs `changed`)
      setTimeout(() => fromComputer("claude-chat", { ...claudeRun }), 0);
      return null;
    case "claude_detach": case "claude_permission": return null;
    case "ai_folders": return [{ cwd: P("codex-only"), lastActive: new Date(NOW - 30 * 60_000).toISOString() }, { cwd: P("ui"), lastActive: new Date(NOW).toISOString() }];
    case "host_info": return { id: MACHINE, name: "Ava's MacBook Pro", os: "macos", appVersion: "0.26.0", addrs: ["192.168.1.20:47199"] };
    case "keep_awake_status": return { on: true, until: null };
    case "keep_awake_set": return null;
    case "claude_projects": return projects;
    case "claude_sessions": return [
      { id: "s1", title: "Fix the failing checkout tests", messageCount: 38, updatedAt: new Date(NOW - 40 * 60_000).toISOString(), gitBranch: "fix/checkout", costUsd: 1.42 },
      { id: "s2", title: "Add Apple Pay to the payment sheet", messageCount: 112, updatedAt: new Date(NOW - 26 * 3_600_000).toISOString(), gitBranch: "feat/apple-pay", costUsd: 4.1 },
      { id: "s3", title: "Keep the cart for visitors who aren't signed in", messageCount: 9, updatedAt: new Date(NOW - 60_000).toISOString(), gitBranch: "feat/guest-cart" },
    ];
    case "ai_sessions": return {
      sessions: [
        { id: "x1", kind: "codex", title: "Speed up the product search", messageCount: 14, updatedAt: new Date(NOW - 3 * 3_600_000).toISOString(), gitBranch: "main", resume: ["resume", "x1"] },
        { id: "a1", kind: "antigravity", title: "Dark mode for the cart", messageCount: 23, updatedAt: new Date(NOW - 30 * 3_600_000).toISOString(), resume: ["--conversation", "a1"] },
        { id: "2026-12-20-10-11-12", kind: "aider", title: "Rename getOrder to findOrder", messageCount: 4, updatedAt: new Date(NOW - 50 * 3_600_000).toISOString(), resume: [] },
      ],
      notes: [{ kind: "cursor", why: "Cursor doesn't document how its CLI keeps chats, so DevCat can't list them.", failed: false }],
    };
    case "ai_conversation": return { markdown: "# Speed up the product search\n\nCodex in `~/Projects/storefront`\n\n## User\n\nWhy is the search slow? The key is token=[hidden]\n\n## Codex\n\nThe query has no index on `products.name`. I added one: 840 ms to 12 ms.\n", messages: 2, hidden: true };
    // `?oldhost`: a DevCat without the sub-agent commands
    case "claude_subagents": case "claude_subagent_transcript": {
      if (new URLSearchParams(location.search).has("oldhost")) throw `'${cmd}' isn't available from a paired device`;
      const mine = args.sessionId === "s2" || args.sessionId === "s9" ? subagents : [];
      if (MOVING && !subagents[0].finished) subagents[0].writtenMs = Date.now() - 2_000;
      if (cmd === "claude_subagents") return { nowMs: Date.now(), total: mine.length, agents: mine.map(({ entries: _, prompt: __, ...a }) => a) };
      const a = mine.find((x) => x.id === args.agentId);
      if (!a) throw `Sub-agent ${args.agentId} not found`;
      return { total: a.entries.length, entries: structuredClone(a.entries.slice(Number(args.from ?? 0))), prompt: args.head ? a.prompt : null };
    }
    case "claude_transcript": {
      const from = args.from == null ? 0 : Number(args.from);
      if (args.sessionId === "s2" || args.sessionId === "s9") return args.from == null ? working : { total: working.length, entries: working.slice(from) };
      const entries = [
      ...Array.from({ length: 6 }, (_, i) => [
        { type: "user", message: { role: "user", content: `Step ${i + 1}: look at the checkout flow and tell me what's slow` } },
        { type: "assistant", message: { role: "assistant", content: [{ type: "text", text: `Here's what I found in step ${i + 1}:\n\n- The **cart total** is computed twice per render\n- \`getShipping()\` calls the API without a cache\n- Images load at full size on mobile` }, { type: "tool_use", id: `read-${i}`, name: "Read", input: { file_path: "src/checkout/Cart.tsx" } }] } },
        { type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: `read-${i}`, content: "" }] } },
      ]).flat(),
      { type: "user", message: { role: "user", content: "Run the checkout tests and fix what fails" } },
      { type: "assistant", message: { role: "assistant", content: [{ type: "text", text: "I'll run the test suite first." }, { type: "tool_use", id: "edit-1", name: "Edit", input: { file_path: `${P("storefront")}/src/checkout/Cart.tsx`, old_string: "const total = sum(items);", new_string: "const total = useMemo(() => sum(items), [items]);" } }, { type: "tool_use", id: "bash-1", name: "Bash", input: { command: "npm test -- checkout" } }] } },
      { type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: "edit-1", content: "" }] } },
    ];
      return args.from == null ? entries : { total: entries.length, entries: entries.slice(Number(args.from)) };
    }
    case "home_dir": return HOME;
    case "fs_list": return files(String(args.dir ?? HOME));
    case "pty_attach": {
      const info = terminals.find((t) => t.id === args.id) ?? terminals[0];
      if (info.id === "T7") return { info, data: btoa(unescape(encodeURIComponent(agyStatus.status !== "waiting" ? agyBox("  Done.") : TRUST ? AGY_TRUST : AGY_ASK))) };
      const screen = info.id === "T5" ? (codexStatus.status === "waiting" ? CODEX_ASK : codexBox("  Done.")) : info.id === "T8" ? (ocStatus.status !== "waiting" ? ocBox("  Done.") : OQ ? OC_QUESTION : ocAsk()) : null;
      if (screen) return { info, data: btoa(unescape(encodeURIComponent(screen))) };
      return { info, data: btoa(unescape(encodeURIComponent(info.program === "zsh" ? "ava@macbook api-gateway % " : info.id === "T6" ? QUESTION : info.id === "T2" || info.id === "T3" ? WORKING : SCREEN))) };
    }
    case "pty_write":
      if (args.id === "T7") agyKeys(String(args.data));
      if (args.id === "T5") codexKeys(String(args.data));
      if (args.id === "T8") ocKeys(String(args.data));
      return null;
    case "pty_detach": return null;
    case "pty_resize": return { resized: true };
    case "pty_open": {
      const t = { id: `T${terminals.length + 1}`, cwd: String(args.cwd ?? HOME), program: String(args.program ?? "zsh"), agent: args.program === "claude", origin: "phone:Mock phone", startedAt: Date.now(), cols: 60, rows: 30 };
      terminals.push(t);
      setTimeout(() => fromComputer("remote-pty-opened", t), 0);
      return t;
    }
    case "pty_close": {
      const i = terminals.findIndex((t) => t.id === args.id);
      if (i >= 0) terminals.splice(i, 1);
      return null;
    }
    case "notify_settings": return { onDone: true, onInput: true, minSeconds: 30, onlyWhenAway: true };
    case "notify_test": return null;
    // `?ask`: an agent waits to change data
    case "mcp_approval_pending": return new URLSearchParams(location.search).has("ask") ? [{ id: "ask-1", agent: "codex", connection: "shop-db", tool: "db_query", statement: "query:\nDELETE FROM carts\nWHERE updated_at < now() - interval '90 days'\ndatabase: shop", tooLong: false }] : [];
    case "mcp_approval_answer": return null;
    // `?pairask`: another computer asks to pair
    case "pair_asks": return new URLSearchParams(location.search).has("pairask") ? [{ requestId: "pr1", name: "Ava's Mac mini", platform: "macos", number: "482 107" }] : [];
    case "pair_ask_answer": return null;
    case "notify_recent": return { boot: "mock", notes: [] };
    case "audit": return [{ at: NOW - 120_000, device: "", deviceName: "Pixel 9", action: "pty_open", detail: "~/Projects/api-gateway (claude)", ok: true }];
    case "agent_decide": case "agent_answer": case "agent_approve": case "agent_models": return cmd === "agent_models" ? [] : null;
    case "list_projects": return [
      { id: "p-shop", name: "Acme Shop", color: "#22c55e", order: 0, folders: [P("storefront"), P("ui")] },
      { id: "p-pay", name: "Payments", color: "#3b82f6", order: 1, folders: [P("api-gateway"), P("payments-worker")] },
      { id: "p-new", name: "Blog", color: "#8b5cf6", order: 2 },
      { id: "p-ui", name: "UI", color: "#eab308", order: 3 },
    ];
    // `?nobots`: a computer without bots yet; `?oldbots`: its DevCat is from before bots
    case "bots_read": case "bots_write":
      if (new URLSearchParams(location.search).has("oldbots")) throw `'${cmd}' isn't available from a paired device`;
      if (args.cmd === "state" && new URLSearchParams(location.search).has("nobots")) return { bots: [], jobs: [], limits: {}, settings: { notify: "all", notifyBots: {}, keepAlive: true }, others: [], keptAlive: false, running: false, version: "" };
      return demoBots(String(args.cmd), (args.args ?? {}) as Record<string, unknown>, fromComputer) ?? null;
    case "agent_close": return null;
    case "agent_open": {
      if (args.ghost) return { ...(demoInvoke("agent_open", { ghostWindow: "mock" }, fromComputer) as object), sessionId: "mock-ghost" };
      // `mock-long`: the demo chat four times over, longer than the screen
      if (args.sessionId === "mock-long") {
        const r = demoInvoke("agent_open", { ...args, sessionId: "demo-chat" }, fromComputer) as { events: { event: string }[] } & Record<string, unknown>;
        const body = r.events.filter((e) => e.event !== "meta" && e.event !== "title");
        return { ...r, sessionId: "mock-long", events: [r.events[0], ...body, ...body, ...body, ...body] };
      }
      // `mock-wait`: the demo chat stopped at the database dump, waiting for an OK
      if (args.sessionId !== "mock-wait") return undefined;
      const r = demoInvoke("agent_open", { ...args, sessionId: "demo-chat" }, fromComputer) as { events: { event: string }[] } & Record<string, unknown>;
      const cut = r.events.findIndex((e) => e.event === "approval");
      return {
        ...r, sessionId: "mock-wait", busy: true, events: r.events.slice(0, cut),
        live: [{ type: "approval", request: { toolUseId: "t3", tool: "db_dump", kind: "exec", summary: "Dump shop-db / shop to ~/Downloads", input: { connection: "shop-db", database: "shop" } } }],
      };
    }
    default: return undefined;
  }
}

function call(cmd: string, args: Record<string, unknown>): unknown {
  calls.push(/^git_(commit|push)$/.test(cmd) ? `${cmd} ${JSON.stringify(args)}` : cmd === "pty_write" || cmd === "pty_open" ? `${cmd} ${JSON.stringify(args.data ?? args.args)}` : cmd === "claude_attach" || cmd === "claude_detach" ? `${cmd} ${args.runId}` : cmd);
  if (fail.has(cmd)) throw `Mock: ${cmd} failed`;
  const mine = phone(cmd, args);
  if (mine !== undefined) return mine;
  const demo = demoInvoke(cmd, args, fromComputer);
  if (demo !== undefined) return demo;
  throw `Not in the mock: ${cmd}`;
}

const machine = { id: MACHINE, name: "Ava's MacBook Pro", addrs: ["192.168.1.20:47199"], os: "macos", appVersion: "0.26.0", access: "full", addedAt: NOW - 86_400_000, lastSeen: NOW, manualAddrs: [], relay: "public" };

export async function invoke<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  await new Promise((r) => setTimeout(r, 60));
  switch (cmd) {
    case "m_info": return { deviceId: "mock-phone", deviceName: "Mock phone", platform: "android", version: "mock", online: [MACHINE] } as T;
    case "m_machines": return (new URLSearchParams(location.search).has("others") ? [machine, { ...machine, id: "mock-office", name: "Office Mac" }] : [machine]) as T;
    case "m_connect": setTimeout(() => emit("m-conn", { id: MACHINE, state: "online" }), 0); return { host: phone("host_info", {}), device: { access: "full" } } as T;
    case "m_call": return call(String(args.cmd), (args.args as Record<string, unknown>) ?? {}) as T;
    case "m_visible": case "m_disconnect": case "m_network_changed": case "m_resume": case "m_set_name": return null as T;
    case "m_background": case "m_background_set": return { supported: true, on: !!args.on, batteryUnrestricted: false } as T;
    default: throw `Not in the mock: ${cmd}`;
  }
}

export type UnlistenFn = () => void;
export async function listen(event: string, h: Handler): Promise<UnlistenFn> {
  const set = handlers.get(event) ?? new Set<Handler>();
  set.add(h);
  handlers.set(event, set);
  if (event === "m-conn") setTimeout(() => ["mock-office", MACHINE].forEach((id) => h({ event, payload: { id, state: "online" } })), 0);
  return () => { set.delete(h); };
}

// plugin-notification
export async function isPermissionGranted() { return true; }
export async function requestPermission() { return "granted"; }
export async function onAction(_cb: unknown) { return { unregister: async () => {} }; }
export function sendNotification(n: unknown) { console.log("[mock] notification", n); }

// plugin-barcode-scanner
export enum Format { QRCode = "QR_CODE" }
export async function checkPermissions() { return "granted"; }
export async function requestPermissions() { return "granted"; }
export async function scan(): Promise<{ content: string }> { throw new Error("No camera in the mock"); }

// plugin-opener
export async function openUrl(u: string) { console.log("[mock] openUrl", u); }

// plugin-deep-link
export async function getCurrent(): Promise<string[] | null> { return null; }
export async function onOpenUrl(): Promise<() => void> { return () => {}; }
