// `pnpm mobile:check-live`: a working Claude Code's screen becomes its status line and newest lines,
// and a running step's time.
import type { Item } from "../../../src/features/agent/model";
import { newLines, readLive, shownText, terminalWorks } from "./livescreen.ts";
import { countsFrom, elapsed, stepSince } from "./steptime.ts";

function eq(a: unknown, b: unknown, what: string) {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${what}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
}
const rule = "─".repeat(62);
const box = ["", rule, "❯ ", rule, "  Haiku │ demo │ ▱▱▱▱▱ 7% │ +0/-0", "  ⏸ manual mode on · esc to interrupt"];
const user = (text: string, during = false): Item => ({ kind: "user", key: "u", text, attachments: [], during });
const answer = (text: string): Item => ({ kind: "answer", key: "a", text, thinking: "", streaming: false, thinkingMs: null, thinkingStart: null });
const step = (input: Record<string, unknown>, status: "running" | "done" = "running"): Item => ({ kind: "tool", key: "t", id: "t", name: "shell", input, status, output: "", request: null });
const nothing = shownText([]);

// Claude Code 2.1.358: a command runs
const running = [
  " ▐▛███▛█   Claude Code v2.1.358",
  "▝▜██████▀  Haiku with medium effort",
  " ▝▝   ▝▝   /tmp/demo",
  "",
  "❯ First write one short sentence about what you will do. Then",
  "  run this exact command with the Bash tool: sleep 40 && seq",
  "  1 4 . Then say done.",
  "",
  "⏺ I'll run the sleep-and-sequence command as you asked.",
  "",
  "  Sleeping 40 seconds then printing sequence 1 to 4 · 9s",
  "  ⎿  $ sleep 40 && seq 1 4 (9s)",
  "     (ctrl+b twice to run in background)",
  "", "", "",
  "✶ Fermenting… (11s · ↓ 121 tokens)",
  "  You've used 80% of your weekly limit · resets Dec 29 at 7…",
  ...box,
];
let live = readLive(running);
eq(live?.status, "Fermenting… (11s · ↓ 121 tokens)", "the status, without its spinner or the warning under it");
eq(live?.lines, ["⏺ I'll run the sleep-and-sequence command as you asked.", "Sleeping 40 seconds then printing sequence 1 to 4 · 9s", "$ sleep 40 && seq 1 4 (9s)"], "this turn's lines, without the message, the hint and the box");
// what the chat shows already is left out: its answer, and the running step
const chat = shownText([
  { kind: "user", key: "u", text: "First write one short sentence about what you will do. Then run this exact command with the Bash tool: sleep 40 && seq 1 4 . Then say done.", attachments: [] },
  { kind: "answer", key: "a", text: "I'll run the **sleep-and-sequence** command as you asked.", thinking: "", streaming: false, thinkingMs: null, thinkingStart: null },
  { kind: "tool", key: "t", id: "t", name: "shell", input: { command: "sleep 40 && seq 1 4", description: "Sleeping 40 seconds then printing sequence 1 to 4" }, status: "running", output: "", request: null },
]);
eq(newLines(live!.lines, chat), [], "nothing shows twice");
eq(newLines(live!.lines, nothing).length, 3, "all of it, to a chat that hasn't read it yet");

// the output's newest lines and a text that isn't in the transcript yet
live = readLive([
  "❯ build it", "",
  "⏺ Building now.", "",
  "⏺ Bash(npm run build)",
  "  ⎿  building step 1 of 8",
  "     building step 2 of 8",
  "     building step 3 of 8",
  "     … +12 lines (ctrl+o to expand)",
  "",
  "⏺ Read 3 files (ctrl+o to expand)",
  "⏺ Running 1 shell command · 7s…",
  "",
  "  The first three steps passed. The next one compiles the",
  "  native module, which is the slow part:",
  "  ┌──────┬──────┐",
  "  │ step │ time │",
  "  └──────┴──────┘",
  "",
  "· Compiling the native module… (2m 14s · ↑ 1.2k tokens · esc to interrupt)",
  "  ⎿  ☐ Report",
  ...box,
]);
eq(live?.status, "Compiling the native module… (2m 14s · ↑ 1.2k tokens)", "an older status, without its key");
eq(newLines(live!.lines, shownText([user("build it"), answer("Building now."), step({ command: "npm run build" })])), [
  "building step 2 of 8", "building step 3 of 8", "The first three steps passed. The next one compiles the", "native module, which is the slow part:",
], "the newest four, without rules, hints and summaries");

// a narrow screen wraps the status
eq(readLive(["✻ Refactoring the payment sheet… (2m 14s · ↓", "  1.2k tokens · esc to interrupt)", ...box])?.status, "Refactoring the payment sheet… (2m 14s · ↓ 1.2k tokens)", "wrapped status");
// a diff's numbered lines are the edit the chat shows
eq(newLines(["12 -  const total = sum(items);", "12 +  const total = useMemo(() => sum(items), [items]);", "Update(src/Cart.tsx)"],
  shownText([step({ path: "/p/src/Cart.tsx", old_string: "const total = sum(items);", new_string: "const total = useMemo(() => sum(items), [items]);" })])), [], "diff and tool header");

// nothing to show: the turn ended, a menu, no message box, a list in an answer, a plain shell
eq(readLive(["❯ build it", "", "⏺ Done. The command printed 1, 2, 3, 4.", "", "✻ Cooked for 43s · done 7:30 PM", "  You've used 80% of your weekly limit · resets Dec 29 at 7…", ...box]), null, "the turn ended");
eq(readLive(["⏺ Interrupted.", "  ⎿  What should Claude do instead?", ...box]), null, "interrupted");
eq(readLive(["✶ Fermenting… (11s)", "", rule, " Bash command", "", "   rm -rf ./data", "", " Do you want to proceed?", " ❯ 1. Yes", "   2. No", "", " esc to cancel"]), null, "a menu is asked");
eq(readLive(["✶ Fermenting… (11s)", rule, " Trust this folder?", " ❯ No, exit", "   Yes"]), null, "no message box");
eq(readLive(["⏺ Two things…", "  · first… ", ...box]), { status: "", lines: ["⏺ Two things…", "· first…"] }, "an answer's own text is no status line");
eq(readLive(["ava@macbook storefront % npm test", "Running…"]), null, "a shell");
eq(readLive([]), null, "nothing");

// only what comes after the last line the chat has: a finished step's output goes with it
const output = ["⏺ Bash(npm test)", "charges a new card", "refunds a captured payment", "⏺ Both tests of the gateway pass now.", "Next I update the changelog for the release."];
eq(newLines(output, shownText([user("test"), step({ command: "npm test" }, "done"), answer("Both tests of the gateway pass now.")])),
  ["Next I update the changelog for the release."], "nothing older than what the chat has");
// an answer stays known however many steps came after it in the turn
const long = [user("go"), answer("I'll look at every file of the project first."), ...Array.from({ length: 30 }, (_, i) => step({ path: `/p/src/f${i}.ts` }, "done"))];
eq(newLines(["⏺ I'll look at every file of the project first."], shownText(long)), [], "after many steps");
// a message sent from the phone that nothing has answered yet doesn't start the turn
eq(newLines(["⏺ I'll look at every file of the project first."], shownText([...long, user("and the tests?")])), [], "a message just sent");
// a short line is in any message by chance: it neither cuts off what's above it nor is left out
const ok = shownText([user("look"), answer("That looks ok to me, I'll run the build."), step({ command: "make" })]);
eq(newLines(["compiling the parser module", "ok", "linking the binary now"], ok), ["compiling the parser module", "ok", "linking the binary now"], "a word in a message");
eq(newLines(["$ make", "ok"], ok), ["ok"], "a short command as a whole is the step's");
eq(newLines(["⏺ Done.", "⏺ Wait, one more file to change."], shownText([user("x"), answer("Done.")])), ["Wait, one more file to change."], "a short answer as a whole is the chat's");
// but the short end of a wrapped line goes with its line
eq(newLines(["⏺ Standing at the edge of the water, you feel how large the world", "is, and how small."],
  shownText([answer("Standing at the edge of the water, you feel how large the world is, and how small.")])), [], "a wrapped message");
eq(newLines(["$ python3 -c 'import time; print(1); time.sleep(25);", "print(2)'"], shownText([step({ command: "python3 -c 'import time; print(1); time.sleep(25); print(2)'" })])), [], "a wrapped command");
eq(newLines(["⏺ Install the packages before you start:", "npm ci"], shownText([answer("Install the packages before you start:\n```sh\nnpm ci\n```")])), [], "a code block in an answer");
// an answer the transcript has, that the screen draws unlike it was written
const results = "Here are the results of the run.\n\n| Test | Result |\n|------|:------:|\n| pay | ok |\n\nAll green.";
const after = (text: string) => shownText([user("test it"), answer(text)]);
// (`readLive` leaves a drawn table out; one too wide for the screen is drawn as lines of its own)
eq(newLines(["⏺ Here are the results of the run.", "All green."], after(results)), [], "what's after a table");
eq(newLines(["Here are the results of the run.", "All green."], after(results)), [], "the same, its first line off the screen");
eq(newLines(["⏺ Here are the results of the run.", "Test: pay", "Result: ok", "All green."], after(results)), [], "a table drawn as lines");
eq(newLines(["⏺ Here are the results of the run.", "Test: pay", "Result: ok", "⏺ Bash(make)"], after(results)), ["Bash(make)"], "an answer that ends in one, and a step after it");
const steps = "Steps to take now:\n\n1. Build it\n1. Run the whole test suite:\n   - unit\n   - end to end\n     - in a browser";
eq(newLines(["⏺ Steps to take now:", "1. Build it", "2. Run the whole test suite:", "a. unit", "b. end to end", "i. in a browser"], after(steps)), [], "lists, renumbered and lettered");
eq(newLines(["2. Run the whole test suite:", "a. unit", "b. end to end", "i. in a browser"], after(steps)), [], "the same, its start off the screen");
const amp = "Write &amp;amp; in the page, and &amp;lt;b&amp;gt; around it.";
eq(newLines(["Write &amp; in the page, and &lt;b&gt; around it."], after(amp)), [], "entities");
const linked = "The fix is in [the release notes](https://example.com/releases/1.2_(beta)) under Payments.";
eq(newLines(["⏺ The fix is in the release notes under Payments."], after(linked)), [], "a link without its address");
eq(newLines(["The fix is in the release notes under Payments."], after(linked)), [], "the same, unmarked");
eq(newLines(["⏺ The fix is in the release notes (https://example.com/releases/1.2_(beta)) under Payments."], after(linked)), [], "and with it");

// a new answer that starts as an older one of the turn did shows while it's written
const head = "⏺ Here are the results of the run.";
eq(newLines([head, "The payment test failed this time:"], after(results)), ["The payment test failed this time:"], "it goes its own way");
eq(newLines([head, "Two are red."], after(results)), ["Two are red."], "also with a short line");
eq(newLines([head, "Test: pay", "Result: failed"], after(results)), ["Test: pay", "Result: failed"], "a table of its own");
eq(newLines([head, "All green.", head, "Not green."], after(results)), ["Not green."], "under the older one");
eq(newLines(["⏺ Here are the results of the second run.", "All green."], after(results)), ["Here are the results of the second run.", "All green."], "another first line");
eq(newLines(["⏺ Done. Now the second part of it."], after("Done.")), ["Done. Now the second part of it."], "longer than a short one");

// a whole file that was written is compared by its start and its end, not read again at each tick
const big = shownText([step({ path: "/p/big.txt", content: `the very first line${"x".repeat(100_000)}the very last line` })]);
eq([big.said.length < 4100, newLines(["the very first line"], big), newLines(["the very last line"], big)], [true, [], []], "capped");

// Claude Code 2.1.358, 80 columns: a message typed while a command runs sits above the status line
const bar = "─".repeat(80);
const queuedBox = ["", bar, "❯ Press up to edit queued messages", bar, "  ⏸ manual mode on · esc to interrupt"];
live = readLive([
  "❯ First write one short sentence about what you will do. Then run this exact",
  "  command with the Bash tool: python3 wait.py .",
  "",
  "⏺ I'll run the timed Python command, then write two paragraphs about the sea.",
  "",
  "  Running timed Python command printing two ticks 25 seconds apart · 6s",
  "  ⎿  $ python3 wait.py (6s · 1 line)",
  "     (ctrl+b twice to run in background)",
  "",
  "❯ Also tell me which day follows Monday.",
  "  ⎿  Queued · ctrl+x ctrl+s to send now",
  "", "",
  "✻ Computing… (8s · ↓ 201 tokens)",
  "", ...queuedBox,
]);
eq(live?.lines, ["⏺ I'll run the timed Python command, then write two paragraphs about the sea.", "Running timed Python command printing two ticks 25 seconds apart · 6s", "$ python3 wait.py (6s · 1 line)"], "a queued message hides nothing");
// 45 columns, two of them: only the last one says so. A command's time wraps to its own line
const narrow = [
  "❯ Run this exact command with the Bash tool:",
  "  python3 wait.py . Then say what it printed.",
  "",
  "⏺ Creating mark.txt and running timed",
  "  two-tick Python command · 7s",
  "  ⎿  $ touch mark.txt && python3 -c 'import",
  "     time; print(\"tick one\", flush=True);",
  "     time.sleep(18); print(\"tick two\")' (8s ·",
  "     1 line)",
  "     (ctrl+b twice to run in background)",
  "",
  "❯ When you are done also tell me which day",
  "  of the week follows Monday, in one word.",
  "",
  "❯ And which day follows Friday?",
];
const narrowStatus = ["", "✢ Catapulting… (9s · ↓ 128 tokens)", "", "─".repeat(45), "❯ Press up to edit queued messages", "─".repeat(45)];
live = readLive([...narrow, "  ⎿  Queued · ctrl+x ctrl+s to send now", ...narrowStatus]);
eq(live?.lines.length, 5, "both queued messages left out, the step's lines stay");
eq(newLines(live!.lines, shownText([user("Run this"), step({ command: "touch mark.txt && python3 -c 'import time; print(\"tick one\", flush=True); time.sleep(18); print(\"tick two\")'" })])), [], "the wrapped step is the chat's");
// once Claude Code has read them, they start a new part
eq(readLive([...narrow, ...narrowStatus])?.lines, [], "read messages");
// a message read before an answer doesn't turn into a queued one
eq(readLive(["❯ first", "", "⏺ An answer to the first message.", "", "❯ second", "  ⎿  Queued · ctrl+x ctrl+s to send now", "", "✶ Processing… (1s)", ...box])?.lines,
  ["⏺ An answer to the first message."], "the message before the answer was read");
// text of an answer while it's written (the status line goes away once it gets long)
const writing = ["⏺ Rivers are among the oldest and most powerful forces shaping the land. Over", "  millions of years, flowing water carves canyons, moves sediment, and builds"];
eq(readLive(["❯ Write about rivers.", "", ...writing, "", "✳ Processing… (1s · ↓ 48 tokens)", "  ⎿  Tip: Continue your session in Claude Code Desktop with /desktop", ...box])?.lines.length, 2, "partial text");
const written = readLive(["❯ Write about rivers.", "", ...writing, "", ...box]);
eq(written?.status, "", "an answer being written has no status line");
eq(written!.lines.length > 0 && newLines(written!.lines, nothing, 8).length > 0, true, "its text shows");
eq(readLive(["❯ Write about rivers.", "", ...writing, "", "❯ and lakes", "  ⎿  Queued · ctrl+x ctrl+s to send now", "", ...box]), written, "with a queued message under it");
eq(readLive(["  the middle of a long answer", "", "  its next paragraph", "", ...box])?.lines, ["the middle of a long answer", "its next paragraph"], "its first line is off the screen");
eq(readLive(["❯ Write about rivers.", "", ...writing, "", "", "  tmux focus-events off · add 'set -g focu…", ...box.slice(1)]), written, "without a notice above the box");
eq(readLive(["⏺ An older answer.", "", "❯ just sent", "", ...box]), null, "nothing of the new turn yet");
// a stopped turn ends with no finished line; a finished one's may wrap
eq(readLive(["❯ run it", "", "  No result recorded for 1 call", "  ⎿  $ python3 wait.py", "  ⎿  Interrupted · What should Claude do instead?", "❯ again", "  ⎿  Queued · ctrl+x ctrl+s to send now", "", "✶ Processing… (1s)", ...box])?.lines, [], "nothing of the stopped turn");
eq(readLive(["✻ Cooked for 12s · done 8:02 PM · 1 shell", "  still running", "", "⏺ Background command \"wait\" completed", "", "· Misting… (1s)", ...box])?.lines, ["⏺ Background command \"wait\" completed"], "a wrapped finished line");

// a permission allowed at the computer leaves the status "waiting": the status line says it goes on
eq([terminalWorks("working", false, false, false), terminalWorks("waiting", false, false, true), terminalWorks("waiting", false, false, false)], [true, true, false], "waiting, with and without a status line");
eq([terminalWorks("waiting", false, true, true), terminalWorks("idle", false, false, true), terminalWorks(undefined, false, false, true), terminalWorks("waiting", true, false, false)], [false, false, false, true], "a menu, an ended turn, an answer from the phone");
// and what Claude Code asks, as it draws it, is never read as running
for (const [width, rest] of [[80, ["   2. Yes, and don’t ask again for: python3 *", "   3. No", "", " tab to amend · ctrl+x r to report unwanted prompt · esc to cancel"]], [45, ["   2. Yes, and don't ask again for touch", "      mark.txt commands in /tmp/demo", "   3. No", "", " tab to amend · esc to cancel"]]] as const) {
  eq(readLive(["⏺ Running timed Python command", "  ⎿  $ python3 wait.py", "", "─".repeat(width), " Bash command", "", "╌".repeat(width), " │ python3 wait.py", "╌".repeat(width), "", " Do you want to proceed?", " ❯ 1. Yes", ...rest]), null, `a permission question, ${width} columns`);
}

// a step's time: not before a permission was answered, but a helper runs on meanwhile
eq([countsFrom(1000, 5000, false), countsFrom(6000, 5000, false), countsFrom(1000, 5000, true)], [5000, 6000, 1000], "from where");

// times
const now = Date.parse("2026-12-24T10:00:00.000Z");
eq(stepSince("a", "2026-12-24T09:56:48.000Z", now), now - 192_000, "from the entry's time");
eq(stepSince("a", "2026-12-24T09:56:48.000Z", now + 5000), now - 192_000, "the same later");
eq(stepSince("b", "2026-12-24T10:03:00.000Z", now), now, "a computer whose clock is ahead: from when it's seen");
eq(stepSince("b", "2026-12-24T10:03:00.000Z", now + 600_000), now, "and stays there");
eq(stepSince("c", "2026-12-20T10:00:00.000Z", now), now, "a time days old");
eq([stepSince("d", undefined, now), stepSince("d", undefined, now + 9000), stepSince("e", "garbage", now)], [now, now, now], "no time: from when it's seen");
eq([-5, 0, 999, 45_000, 60_000, 192_000, 185_000, 3_729_000].map(elapsed), ["0s", "0s", "0s", "45s", "1m 00s", "3m 12s", "3m 05s", "1h 02m"], "how long");

console.log("livescreen: ok");
