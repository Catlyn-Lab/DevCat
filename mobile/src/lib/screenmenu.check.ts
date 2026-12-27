// `pnpm mobile:check-menu`: a terminal's screen becomes the menu's question and options.
import { hasPrompt, hasSelection, readMenu, sameMenu, takesText } from "./screenmenu.ts";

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
