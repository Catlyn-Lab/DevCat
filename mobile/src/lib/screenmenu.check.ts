// `pnpm mobile:check-menu`: a terminal's screen becomes the menu's question and options.
import { readMenu, sameMenu, takesText } from "./screenmenu.ts";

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
console.log("screenmenu: ok");
