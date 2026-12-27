// `pnpm mobile:check-menu`: a terminal's screen becomes the menu's question and options.
import { hasPrompt, hasSelection, menuOf, readMenu, sameMenu, selectionOf, takesText } from "./screenmenu.ts";

function eq(a: unknown, b: unknown, what: string) {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${what}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
}
const rule = "─".repeat(60);

// a permission prompt in a box
let m = readMenu([
  "⏺ Bash(npm test)", "╭──────────────────────────────╮", "│ Bash command                 │", "│                              │", "│   npm test                   │", "│                              │",
  "│ Do you want to proceed?      │", "│ ❯ 1. Yes                     │", "│   2. Yes, and don't ask again│", "│   3. No, and tell Claude what to do │", "╰──────────────────────────────╯",
]);
eq(m?.question, "Bash command\n\nnpm test\n\nDo you want to proceed?", "the question, without the box");
eq(m?.options.map((o) => [o.n, o.label, o.current]), [["1", "Yes", true], ["2", "Yes, and don't ask again", false], ["3", "No, and tell Claude what to do", false]], "options");
eq(takesText(m!), false, "Yes takes no text");

// a question with descriptions, a divider between the options and a hint under them
m = readMenu([
  "⏺ Two ways to do it.", rule, "←  ☐ Auth  ✔ Submit  →", "", "Which login should we use?", "",
  "❯ 1. OAuth (Recommended)", "     Users sign in with their company account", "     and nothing is stored here", "  2. Password", "     Simple, but we keep a hash", "  3. Type something.", rule, "  4. Chat about this", "", "Enter to select · Tab/Arrow keys to navigate · Esc to cancel",
]);
eq(m?.question, "Which login should we use?", "the question, without the steps");
eq(m?.options.map((o) => [o.label, o.description]), [["OAuth (Recommended)", "Users sign in with their company account and nothing is stored here"], ["Password", "Simple, but we keep a hash"], ["Type something.", ""], ["Chat about this", ""]], "descriptions");

// checkboxes
m = readMenu(["Which ones?", "  1. [ ] Tests", "❯ 2. [✔] Docs", "  3. [ ] Type something", "     Next"]);
eq(m?.options.map((o) => [o.label, o.checked]), [["Tests", false], ["Docs", true], ["Type something", false]], "checkboxes");
eq(sameMenu(m, readMenu(["Which ones?", "❯ 1. [✔] Tests", "  2. [✔] Docs", "  3. [ ] Type something"])), true, "ticking keeps the menu");

// not a menu: a list in an answer, and an earlier message of the user's above the prompt
eq(readMenu(["⏺ Steps:", "  1. Build", "  2. Test", "", "❯ "]), null, "a list in an answer");
eq(readMenu(["❯ 1. fix the header", "  2. fix the footer", "", "⏺ Both are fixed.", "", rule, "❯ ", rule, "  bypass permissions on"]), null, "an earlier message");
eq(readMenu([]), null, "nothing");
// a list in the answer above the menu isn't mixed in
m = readMenu(["  1. Build", "  2. Test", rule, "Ready?", "❯ 1. Yes", "  2. No"]);
eq([m?.question, m?.options.length], ["Ready?", 2], "only the last list");
// a long command is shown whole; a dashed line inside a dialog doesn't end it
const long = Array.from({ length: 20 }, (_, n) => `   step ${n + 1}`);
m = readMenu([rule, " Bash command", "", "   rm -rf ./data", ...long, "", " Do you want to proceed?", " ❯ 1. Yes", "   2. No"]);
eq([m?.question.includes("rm -rf ./data"), m?.cut], [true, false], "all of a long command");
m = readMenu([...long, " Do you want to proceed?", " ❯ 1. Yes", "   2. No"]);
eq(m?.cut, true, "the start isn't on the screen");
const edit = (line: string) => readMenu([rule, " Edit file", " Cart.tsx", "╌".repeat(60), `  1 - ${line}`, "╌".repeat(60), " Make this edit?", " ❯ 1. Yes", "   2. No"]);
eq(edit("a")?.question, "Edit file\nCart.tsx\n1 - a\nMake this edit?", "the diff shows");
eq(sameMenu(edit("a"), edit("b")), false, "another edit is another menu");

// where typed text goes
const box = [rule, "❯ ", rule, "  bypass permissions on"];
eq(hasPrompt(["❯ earlier message", "", "⏺ Done.", "", ...box]), true, "the message box");
eq(hasPrompt(["❯ earlier message", "", rule, " Pick one", " ❯ 2. No"]), false, "a menu whose top is cut off");
eq(hasPrompt(["  3. Type something.", rule, "❯ 4. Chat about this"]), false, "its last option, under a line");
eq(hasSelection([" ❯ 2. No"]), true, "its selected option");
eq(takesText({ question: "", cut: false, options: [{ n: "1", label: "Fix the type error", description: "", current: true, checked: null }] }), false, "not a text field");

// Antigravity (made-up screens, laid out as `agy` draws them)
const line = "─".repeat(60);
const perm = ["Command", line, "", "Requesting permission for:", "   npm run build", "", "Run this command?",
  "> 1. Yes, run command", "  2. Yes, and always allow in this conversation for commands that start with", "     'npm'", "  3. No, cancel", "",
  "  ↑/↓ Navigate · tab Amend · ctrl+g edit/expand command", "esc to cancel                                    ⚑ 1 needs you"];
m = readMenu(perm, true);
eq(m?.options.map((o) => o.label), ["Yes, run command", "Yes, and always allow in this conversation for commands that start with", "No, cancel"], "its permission menu");
eq([m?.options[1].description, m?.options[0].keys, m?.submit, m?.writing], ["'npm'", undefined, undefined, undefined], "a digit picks");
eq(m?.question, "Requesting permission for:\nnpm run build\n\nRun this command?", "what it asks");
eq(hasPrompt(perm), false, "no message box under a menu");

const trust = ["Do you trust the contents of this folder?", "", "/w/shop", "", "> Yes, I trust this folder", "  No, exit", "", "  ↑/↓ Navigate · enter Confirm"];
m = readMenu(trust, true);
eq(m?.options.map((o) => [o.label, o.keys, o.current]), [["Yes, I trust this folder", "\r", true], ["No, exit", "\x1b[B\r", false]], "a list without numbers: arrows and Enter");
eq(readMenu(trust), null, "Antigravity's only");
const lower = trust.map((l) => l.replace("> Yes", "  Yes").replace("  No, exit", "> No, exit"));
eq(readMenu(lower, true)?.options.map((o) => o.keys), ["\x1b[A\r", "\r"], "from where the mark is");
// a wrapped option, or a description under one, would count as an option: a tap picked the wrong one
const listed = (...rows: string[]) => readMenu(["Which model?", "", ...rows, "", "  ↑/↓ Navigate · enter Select"], true);
eq(listed("> Gemini 3 Pro (High), best for long tasks and", "    large repositories", "  Gemini 3 Flash", "  Claude Sonnet"), null, "the marked one wraps");
eq(listed("  Gemini 3 Pro (High), best for long tasks and", "    large repositories", "> Gemini 3 Flash", "  Claude Sonnet"), null, "another one wraps");
eq(listed("> Gemini 3 Pro", "  Gemini 3 Flash", "    fast"), null, "a description");
eq(listed("> Gemini 3 Pro", "  Gemini 3 Flash", "  Claude Sonnet")?.options.map((o) => o.label), ["Gemini 3 Pro", "Gemini 3 Flash", "Claude Sonnet"], "one line each");
eq(readMenu([...trust.slice(0, -1), "  press any key"], true), null, "no hint, no list");
eq(readMenu(["> a quoted line", "  and more", "", "Done."], true), null, "an answer's text");

const several = ["Question", line, "", "Question 1/1: Which ones?", "", "> 1. [ ] a", "  2. [x] b", "  3. Write-in...", "", "  ↑/↓ Navigate · space Toggle · enter Submit · esc Skip"];
m = readMenu(several, true);
eq([m?.options.map((o) => o.checked), m?.submit], [[false, true, null], "\r"], "Enter sends the ticks");
eq(readMenu(several)?.submit, undefined, "Claude Code goes on with the right arrow");

const writing = ["Question", line, "", "Question 1/1: Name it", "", "  1. x", "  2. y", "> 3. Write-in...", "", "  Your answer:", "", "  enter Submit · esc Back"];
m = readMenu(writing, true);
eq([m?.writing, takesText(m!)], [true, true], "the typed answer");
eq(takesText(readMenu(several, true)!), false, "a menu still to be picked from");

console.log("screenmenu: ok");

// ---- Codex (laid out as codex 0.179 draws them, made-up words)
const codexRule = "─".repeat(60);
const codexAsk = [
  "› Add a dark mode switch", "", "• I'll run the build.", "", "    ▸ Running npm run build", "", "", "  Would you like to run the following command?", "",
  "  Environment: local", "", "  Reason: May I write the build output?", "", "  $ npm run build", "", "",
  "› 1. Yes, proceed (y)", "  2. Yes, and don't ask again for commands that start with `npm`", "     (p)", "  3. No, and tell Codex what to do differently (esc)", "", "  Press enter to confirm or esc to cancel",
];
m = menuOf("codex", codexAsk);
eq(m?.question, "Would you like to run the following command?\n\nEnvironment: local\n\nReason: May I write the build output?\n\n$ npm run build", "Codex: the question, without the chat above");
eq([m?.cut, m?.options.map((o) => [o.n, o.current])], [false, [["1", true], ["2", false], ["3", false]]], "Codex: options");
eq(m?.options[1].label, "Yes, and don't ask again for commands that start with `npm` (p)", "Codex: a wrapped option is one");
eq(menuOf("codex", ["  Trust this folder? Codex can edit files here.", "", "› 1. Trust and continue", "  2. Back", "", "  enter continue · esc back"])?.options.length, 2, "Codex: the folder question");
eq(menuOf("codex", ["• Steps:", "", "› 1. Read the file", "  2. Change it", codexRule, "› Ask Codex to do anything", codexRule]), null, "Codex: a list in the chat, over the message box");
eq(menuOf("codex", ["• Steps:", "", "› 1. Read the file", "  2. Change it"]), null, "Codex: no hint under it");
eq(hasPrompt(["• Done.", codexRule, "› Ask Codex to do anything", codexRule, "  GPT low · /w"]), true, "Codex: its message box");

eq(selectionOf("codex", ["› 1. fix the header", "", "• Done.", "", "› Ask Codex to do anything", "", "  GPT low · /w"]), false, "Codex: a sent numbered message isn't a question");
eq(selectionOf("codex", ["› 1. fix it", "• Working (5s • esc to interrupt)", "› Ask Codex to do anything", "  GPT"]), false, "Codex: nor while it works");
eq(selectionOf("codex", ["› 2. Yes, always", "  3. No", "", "  Press enter to confirm or esc to cancel"]), true, "Codex: a dialog cut off at the top");
eq(selectionOf("opencode", ["> 1. quoted"]), false, "opencode: nothing is selected by a sign");
eq([selectionOf(null, ["❯ 2. No"]), selectionOf("antigravity", ["> 2. No"])], [true, true], "the others as before");

// ---- opencode (as 1.18 draws them, made-up words)
/** The selected button has another background: its column is given. */
const look = (row: number, col: number) => (rows: string[], selected: string) => (rows[row].slice(col).startsWith(selected) ? "marked" : "plain");
const ocMenu = (rows: string[], selected: string) => menuOf("opencode", rows, (r, c) => look(r, c)(rows, selected));
const permission = [
  "  ▣  Build · GLM", "  ┃", "  ┃  △ Permission required", "  ┃    # Shell command", "  ┃", "  ┃  $ npm run build", "  ┃", "  ┃", "  ┃   Allow once   Allow always   Reject   ctrl+f fullscreen  ⇆ select  enter confirm", "  ┃", "",
];
m = ocMenu(permission, "Allow once");
eq(m?.question, "Permission required\n# Shell command\n$ npm run build", "opencode: what it asks");
eq(m?.options.map((o) => [o.label, o.current, o.keys]), [["Allow once", true, "\r"], ["Allow always", false, "\x1b[C\r"], ["Reject", false, "\x1b[C\x1b[C\r"]], "opencode: buttons");
eq(ocMenu(permission, "Reject")?.options.map((o) => o.keys), ["\x1b[D\x1b[D\r", "\x1b[D\r", "\r"], "opencode: from where the selection is");
eq(menuOf("opencode", permission), null, "opencode: without colors there's no telling what's selected");
eq(menuOf("opencode", permission, () => "plain"), null, "opencode: none marked");
const narrow = ["  ┃  △ Permission required", "  ┃  $ ls", "  ┃", "  ┃   Allow once   Allow always   Reject", "  ┃", "  ┃  ctrl+f fullscreen  ⇆ select  enter confirm", "  ┃"];
eq(ocMenu(narrow, "Allow always")?.options.map((o) => o.current), [false, true, false], "opencode: narrow");
eq(ocMenu(["  ┃  △ Always allow", "  ┃", "  ┃  - npm *", "  ┃", "  ┃   Confirm   Cancel        ⇆ select  enter confirm"], "Confirm")?.options.map((o) => o.label), ["Confirm", "Cancel"], "opencode: allow always asks again");

const ocQuestion = (...third: string[]) => [
  "     → Asked 1 question", "  ▣  Build · GLM", "  ┃", "  ┃  Which login should we use?", "  ┃", "  ┃  1. OAuth", "  ┃     Sign in with the company account", "  ┃  2. Password", "  ┃     Simple",
  "  ┃  3. Type your own answer", ...third, "  ┃", "  ┃  ↑↓ select  enter submit  esc dismiss", "  ┃", "",
];
m = menuOf("opencode", ocQuestion());
eq([m?.question, m?.options.map((o) => [o.n, o.label, o.description, o.checked]), m?.writing], ["Which login should we use?", [["1", "OAuth", "Sign in with the company account", null], ["2", "Password", "Simple", null], ["3", "Type your own answer", "", null]], undefined], "opencode: a question");
eq(menuOf("opencode", ocQuestion("  ┃     magic li"))?.writing, true, "opencode: its own answer is typed under it");
m = menuOf("opencode", ["  ┃   Fruits   Confirm", "  ┃", "  ┃  Which fruits? (select all that apply)", "  ┃", "  ┃  1. [✓] Apple", "  ┃  2. [ ] Pear", "  ┃", "  ┃  ⇆ tab  ↑↓ select  enter toggle  esc dismiss", "  ┃"]);
eq([m?.question, m?.options.map((o) => o.checked), m?.submit], ["Which fruits? (select all that apply)", [true, false], undefined], "opencode: several to tick, the right arrow goes on");
m = menuOf("opencode", ["  ┃   Fruits   Confirm", "  ┃", "  ┃  Review", "  ┃", "  ┃  Fruits: Apple", "  ┃", "  ┃  ⇆ tab  enter submit  esc dismiss", "  ┃"]);
eq([m?.question, m?.options.map((o) => [o.label, o.keys])], ["Review\nFruits: Apple", [["Submit answers", "\r"], ["Dismiss", "\x1b"]]], "opencode: the review of the answers");
eq(menuOf("opencode", ["  1. OAuth", "  2. Password", "  ┃", "  ┃  Ask anything...", "  ╹▀▀▀▀▀▀"]), null, "opencode: a list in the chat");
eq(menuOf("claude", ["❯ 1. Yes", "  2. No"])?.options.length, 2, "the others are read as before");
