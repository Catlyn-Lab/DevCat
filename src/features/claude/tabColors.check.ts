// `pnpm check:tab-colors`: which chat tab has which color (./tabColors.ts), and that text stays
// readable on the tints. Runs under plain Node (type stripping): no node:* imports.
import { MAX_SAVED, TAB_COLORS, TINT, adopt, carry, colorOf, parseSaved, setColor, type TabColors } from "./tabColors.ts";

function eq(actual: unknown, expected: unknown, what: string) {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${what}\n  expected ${e}\n  actual   ${a}`);
}

const none: TabColors = { saved: {}, pending: {} };

// a color goes with its session: another tab on that session has it, another session doesn't
let c = setColor(setColor(none, "t1", "s1", "red"), "t2", "s2", "blue");
eq([colorOf(c, "t1", "s1"), colorOf(c, "t2", "s2"), colorOf(c, "t9", "s1"), colorOf(c, "t1", "s3"), colorOf(c, "t1", null)], ["red", "blue", "red", undefined, undefined], "per session");
// saved and read back (a restart)
eq(colorOf({ saved: parseSaved(JSON.stringify(c.saved)), pending: {} }, "new tab", "s1"), "red", "kept over a restart");
// reset: the usual look again, and nothing stored
eq(setColor(c, "t1", "s1", null).saved, { s2: "blue" }, "reset");
// no session id yet: the tab holds it, then it goes with the session
c = setColor(none, "t1", null, "green");
eq([colorOf(c, "t1", null), c.saved], ["green", {}], "held by the tab");
c = adopt(c, "t1", "s1");
eq([c, colorOf(c, "t1", null)], [{ saved: { s1: "green" }, pending: {} }, undefined], "with the session once it has an id; a new session starts plain");
// a ghost chat leaves nothing behind
c = adopt(setColor(none, "g", "gs", "pink", false), "g", "gs", false);
eq([c.saved, colorOf(c, "g", "gs")], [{}, "pink"], "ghost chat: shown, not saved");
// /clear: the new session takes the color along, unless it has one
c = setColor(setColor(none, "t", "a", "red"), "u", "b", "blue");
eq([carry(c, "a", "new").saved.new, carry(c, "a", "b").saved.b, carry(c, null, "new")], ["red", "blue", c], "carried over");
// junk in storage is left out
eq([parseSaved("not json"), parseSaved("[1]"), parseSaved('{"a":"red","b":"nope","c":3}')], [{}, {}, { a: "red" }], "parsing");
// bounded: the longest untouched go first
c = none;
for (let i = 0; i <= MAX_SAVED; i++) c = setColor(c, "t", `s${i}`, "red");
eq([Object.keys(c.saved).length, c.saved.s0, c.saved[`s${MAX_SAVED}`]], [MAX_SAVED, undefined, "red"], "bounded");

// --- contrast (WCAG): the title on a tinted tab is at least 4.5 : 1 on the darkest and lightest themes
const rgb = (hex: string) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
const lum = (c: number[]) => c.map((v) => v / 255).map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)).reduce((a, v, i) => a + v * [0.2126, 0.7152, 0.0722][i], 0);
const contrast = (a: number[], b: number[]) => { const [x, y] = [lum(a), lum(b)].sort((p, q) => q - p); return (x + 0.05) / (y + 0.05); };
/** fg, then the tab backgrounds (app: other tabs, panel: the shown one) of the themes' extremes. */
const themes = { dark: { fg: "#e6e8ec", app: "#16121f", panel: "#23181c" }, light: { fg: "#2a2620", app: "#e9eef5", panel: "#f8fafc" } };
let worst = 99;
for (const t of Object.values(themes)) {
  for (const color of TAB_COLORS) {
    for (const [bg, percent] of [[t.app, TINT.inactive], [t.panel, TINT.active]] as const) {
      const mixed = rgb(bg).map((v, i) => v + (rgb(color.hex)[i] - v) * (percent / 100));
      worst = Math.min(worst, contrast(rgb(t.fg), mixed));
    }
  }
}
if (worst < 4.5) throw new Error(`contrast on a tinted tab drops to ${worst.toFixed(2)}`);

console.log(`tab colors: ok (lowest contrast ${worst.toFixed(1)} : 1)`);
