// `pnpm mobile:check-live`: a working Claude Code's screen becomes its status line and newest lines,
// and a running step's time.
import { newLines, readLive, shownText } from "./livescreen.ts";
import { elapsed, stepSince } from "./steptime.ts";

function eq(a: unknown, b: unknown, what: string) {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${what}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
}
const rule = "─".repeat(62);
const box = ["", rule, "❯ ", rule, "  Haiku │ demo │ ▱▱▱▱▱ 7% │ +0/-0", "  ⏸ manual mode on · esc to interrupt"];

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
eq(live?.lines, ["I'll run the sleep-and-sequence command as you asked.", "Sleeping 40 seconds then printing sequence 1 to 4 · 9s", "$ sleep 40 && seq 1 4 (9s)"], "this turn's lines, without the message, the hint and the box");
// what the chat shows already is left out: its answer, and the running step
const chat = shownText([
  { kind: "user", key: "u", text: "First write one short sentence about what you will do. Then run this exact command with the Bash tool: sleep 40 && seq 1 4 . Then say done.", attachments: [] },
  { kind: "answer", key: "a", text: "I'll run the **sleep-and-sequence** command as you asked.", thinking: "", streaming: false, thinkingMs: null, thinkingStart: null },
  { kind: "tool", key: "t", id: "t", name: "shell", input: { command: "sleep 40 && seq 1 4", description: "Sleeping 40 seconds then printing sequence 1 to 4" }, status: "running", output: "", request: null },
]);
eq(newLines(live!.lines, chat), [], "nothing shows twice");
eq(newLines(live!.lines, []).length, 3, "all of it, to a chat that hasn't read it yet");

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
eq(newLines(live!.lines, ["Building now.", "npm run build"]), [
  "building step 2 of 8", "building step 3 of 8", "The first three steps passed. The next one compiles the", "native module, which is the slow part:",
], "the newest four, without rules, hints and summaries");

// a narrow screen wraps the status
eq(readLive(["✻ Refactoring the payment sheet… (2m 14s · ↓", "  1.2k tokens · esc to interrupt)", ...box])?.status, "Refactoring the payment sheet… (2m 14s · ↓ 1.2k tokens)", "wrapped status");
// a diff's numbered lines are the edit the chat shows
eq(newLines(["12 -  const total = sum(items);", "12 +  const total = useMemo(() => sum(items), [items]);", "Update(src/Cart.tsx)"],
  ["/p/src/Cart.tsx", "const total = sum(items);", "const total = useMemo(() => sum(items), [items]);"]), [], "diff and tool header");

// nothing to show: the turn ended, a menu, no message box, a list in an answer, a plain shell
eq(readLive(["❯ build it", "", "⏺ Done. The command printed 1, 2, 3, 4.", "", "✻ Cooked for 43s · done 7:30 PM", "  You've used 80% of your weekly limit · resets Dec 29 at 7…", ...box]), null, "the turn ended");
eq(readLive(["⏺ Interrupted.", "  ⎿  What should Claude do instead?", ...box]), null, "interrupted");
eq(readLive(["✶ Fermenting… (11s)", "", rule, " Bash command", "", "   rm -rf ./data", "", " Do you want to proceed?", " ❯ 1. Yes", "   2. No", "", " esc to cancel"]), null, "a menu is asked");
eq(readLive(["✶ Fermenting… (11s)", rule, " Trust this folder?", " ❯ No, exit", "   Yes"]), null, "no message box");
eq(readLive(["⏺ Two things…", "  · first… ", ...box]), null, "an answer's own text");
eq(readLive(["ava@macbook storefront % npm test", "Running…"]), null, "a shell");
eq(readLive([]), null, "nothing");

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
