// Demo data for the bots area (`vite --mode demo`, and the phone's `mobile:mock`). All invented.
type Emit = (event: string, payload: unknown) => void;
const NOW = Date.now();
const min = (m: number) => NOW - m * 60_000;

const rule = (kind: string, text: string, patterns: string[] = []) => ({ id: text.slice(0, 12), kind, text, patterns });
const RULES = [
  rule("auto", "Write code in a branch of its own"), rule("auto", "Fix failing checks and review comments"), rule("auto", "Read, search, edit and test in the project folder"),
  rule("ask", "Push to GitHub, open or merge a pull request", ["Bash(git push:*)", "Bash(gh pr merge:*)"]), rule("ask", "Add a new package", ["Bash(npm install:*)"]),
  rule("never", "Force push, or delete a remote branch", ["Bash(git push --force:*)"]),
];
const tg = { enabled: false, username: "", chat: "", chatName: "", user: "", sendAnswers: true, sendQuestions: true, sendProblems: true, sendFiles: false, sendLink: true, allowMessages: true, allowApprovals: false, instructions: "", quietFrom: "", quietTo: "", remind: { on: true, minutes: 5, hours: { from: "08:00", to: "22:00", days: [] as number[] } } };
const none = { code: null, asking: null, problem: null, running: false, hasToken: false };
const bot = (id: string, name: string, x: object) => ({
  id, name, admin: false, projectId: "p-shop", project: "Acme Shop", folder: "/tmp/devcat-demo/storefront", role: "", instructions: "", rules: RULES, accounts: [{ provider: "claude", model: "opus" }, { provider: "p-codex", model: "" }],
  effort: "high", mode: "auto", fullAccess: false, hours: { from: "", to: "", days: [] }, plans: [], paused: false, telegram: tg, service: null, createdAt: min(9000),
  history: [{ id: "h2", at: min(1500), by: "Admin (you said yes)", what: "Asks before it adds a package", before: { name, role: "", instructions: "", rules: RULES.slice(0, 4) } }, { id: "h1", at: min(9000), by: "Admin (you said yes)", what: "Made the bot", before: { name: "", role: "", instructions: "", rules: [] } }],
  status: "idle", needs: 0, queued: 0, job: null, doing: null, writing: null, tokensAt: null, telegramNow: none, last: { at: min(20), text: "Done", from: "bot" }, ...x,
});

const bots = [
  bot("admin-pshop", "Admin", { admin: true, role: "Makes the bots of this project with you, gives them work, and tells you how it goes." }),
  bot("b-mira", "Mira", { role: "Builds features and fixes bugs in the storefront.", instructions: "Keep pull requests small. Put the reason in the description.", status: "working", job: "j-mira", doing: "Bash npm test -- cart", agents: ["Check the checkout page for the same problem"], writing: "The cart total is right now. Running the whole test suite once more before I take the screenshot.", plans: [{ id: "p1", text: "Look at the failing checks of our pull requests and fix them", schedule: { kind: "every", minutes: 60 }, enabled: true, nextMs: NOW + 25 * 60_000 }] }),
  bot("b-otto", "Otto", { last: { at: min(75), text: "May I merge #219? It's approved and every check passes.", from: "bot" }, role: "Reviews every open pull request against our checklist.", status: "asks", needs: 1, queued: 1, job: "j5", telegram: { ...tg, enabled: true, username: "@acme_otto_bot", chat: "1", chatName: "Sam" }, telegramNow: { ...none, hasToken: true, running: true } }),
  bot("b-juno", "Juno", { role: "Watches the staging site and writes a report every Monday.", hours: { from: "06:00", to: "22:00", days: [1, 2, 3, 4, 5] }, plans: [{ id: "p2", text: "Write the weekly report and send it as a PDF", schedule: { kind: "daily", time: "09:00", days: [1] }, enabled: true, nextMs: NOW + 40 * 3600_000 }] }),
];
const me = (id: string) => ({ kind: "bot", id, name: bots.find((b) => b.id === id)?.name ?? "", via: "", computer: "" });
const you = (via = "app") => ({ kind: "user", id: "", name: "you", via, computer: "" });
const job = (id: string, b: string, title: string, state: string, start: number, took: number, x: object = {}) => ({ id, bot: b, kind: "task", title, text: title, from: me("admin-pshop"), handover: null, state, createdAt: min(start + 1), startedAt: min(start), finishedAt: state === "working" ? null : min(start - took), result: "", provider: "claude", ...x });
const jobs = [
  job("j-mira", "b-mira", "The cart keeps the discount after a page reload", "working", 14, 0),
  job("j1", "b-mira", "Filter orders by country", "done", 420, 55), job("j2", "b-mira", "Fix the failing checkout test", "done", 760, 22), job("j3", "b-mira", "Update the date picker", "failed", 1010, 30),
  job("j4", "b-otto", "Review #218", "done", 330, 18, { from: me("b-mira") }), job("j5", "b-otto", "Review #219", "done", 90, 14), job("j6", "b-otto", "Review #211", "done", 1200, 25),
  job("j7", "b-juno", "Check staging", "done", 180, 8), job("j8", "b-juno", "Check staging", "done", 540, 9), job("j9", "b-juno", "Check staging", "done", 900, 8), job("j10", "b-juno", "Check staging", "done", 1260, 9),
  job("j11", "admin-pshop", "What is everyone doing?", "done", 36, 2, { from: you() }),
];
const it = (id: string, at: number, from: object, kind: string, text: string, data: unknown = null, state = "", j = "") => ({ id, at: min(at), from, kind, text, data, state, job: j });
const handover = { task: "The cart keeps the discount after a page reload", done: "Found the cause: the discount is only kept in memory (src/cart/store.ts)", left: "Save it with the cart, test it, and show the page", finishedWhen: "npm test passes and the total stays the same after a reload", branch: "fix/cart-discount" };
const chats: Record<string, ReturnType<typeof it>[]> = {
  "admin-pshop": [
    it("a1", 60, you(), "text", "I need a bot that looks after our pull requests"),
    it("a2", 59, me("admin-pshop"), "draft", "A new bot: Otto", { bot: bots[2] }, "allowed", "j11"),
    it("a3", 58, { kind: "system" }, "notice", "Otto is ready. Open its chat and tell it what to do, or ask me to."),
    it("a4", 36, you("phone"), "text", "What is everyone doing?"),
    it("a5", 34, me("admin-pshop"), "text", "**Mira** is fixing the cart discount and has about ten minutes left. **Otto** finished the review of #219 and waits for your yes to merge it. **Juno** checked staging three hours ago: all fine.", null, "", "j11"),
    it("a6", 15, me("admin-pshop"), "task", handover.task, { to: "Mira", toId: "b-mira" }, "", "j11"),
    it("a7", 5, me("admin-pshop"), "change", "Otto merges by itself when all checks pass", { botId: "b-otto", bot: "Otto", what: "Merges by itself when all checks pass", before: { name: "Otto", role: "Reviews", instructions: "", rules: RULES }, after: { name: "Otto", role: "Reviews", instructions: "", rules: [rule("auto", "Merge a reviewed pull request when all checks pass", ["Bash(gh pr merge:*)"]), ...RULES.filter((r) => !r.text.startsWith("Push")), rule("ask", "Push to GitHub, open a pull request", ["Bash(git push:*)"])] } }, "open", "j11"),
  ],
  "b-mira": [
    it("m1", 15, { kind: "agent", name: "claude-code", via: "claude-code" }, "task", handover.task, { handover }, "", "j-mira"),
    it("m2", 14, me("b-mira"), "say", "Understood: the discount has to survive a reload. I'll save it with the cart, add a test, and show you the page.", null, "", "j-mira"),
    it("m3", 4, me("b-mira"), "file", "The cart after a reload: the discount is still there.", { file: "shot.png", name: "screenshot.png", size: 48213, image: true }, "", "j-mira"),
  ],
  "b-otto": [
    it("o1", 76, me("b-otto"), "text", "#219 looks good: small, tested, and the names are clear. One thing I'd change later: the date is formatted in two places.", null, "", "j5"),
    it("o2", 75, me("b-otto"), "approval", "May I merge #219? It's approved and every check passes.", { tool: "Bash", purpose: "Merge pull request 219 (the date picker) into the main branch. It's approved and every check passes.", detail: "gh pr merge 219 --squash --delete-branch", why: "your rule says so: Merge a pull request", always: true, live: true }, "open", "j5"),
    it("o3", 12, you(), "text", "Which pull requests are still open?"),
  ],
  "b-juno": [
    it("u1", 4300, { kind: "schedule" }, "task", "Write the weekly report and send it as a PDF", null, "", "j10"),
    it("u2", 4290, me("b-juno"), "file", "Last week on staging", { file: "report.pdf", name: "week-51.pdf", size: 182044, image: false }, "", "j10"),
    // (a run that found nothing, as DevCat 0.47 and older wrote it down: not shown)
    it("u6", 240, { kind: "schedule" }, "task", "Check staging", null, "", "j8"), it("u7", 239, me("b-juno"), "text", "Nothing new.", null, "", "j8"),
    it("u4", 181, me("b-juno"), "question", "Two links on staging lead to a 404: /sale and /gifts. Should I hide them until the pages are there?", { questions: [{ question: "Two links on staging lead to a 404: /sale and /gifts. Should I hide them until the pages are there?", options: [{ label: "Hide them" }, { label: "Leave them" }] }] }, "open", "j7"),
    it("u5", 179, me("b-juno"), "approval", "Delete the 14 preview deployments that are older than a month", { run: "./scripts/prune-previews.sh --older 30d", tool: "Bash" }, "open", "j7"),
    it("u3", 180, me("b-juno"), "text", "Staging is fine. The home page loads in 0.9 s, two images are missing their alt text.", null, "", "j7"),
  ],
};
const steps = [
  { at: min(14), kind: "start", text: "Claude Code · opus" }, { at: min(14), kind: "text", text: "I'll look at how the cart is stored first." }, { at: min(13), kind: "tool", text: "Read src/cart/store.ts" },
  { at: min(13), kind: "output", text: "export const cart = create((set) => ({\n  items: [],\n  discount: null,\n}));" }, { at: min(11), kind: "tool", text: "Edit src/cart/store.ts" }, { at: min(11), kind: "output", text: "Updated 2 places" },
  { at: min(9), kind: "tool", text: "Bash npm test -- cart" }, { at: min(9), kind: "output", text: " PASS  src/cart/store.test.ts\n  cart\n    ✓ keeps the discount after a reload (12 ms)\n    ✓ adds an item (3 ms)\n    ✓ removes an item (2 ms)\n    ✓ counts the total (2 ms)\n\nTests: 4 passed, 4 total\nTime:  1.3 s\nRan all test suites matching /cart/." },
  { at: min(4), kind: "tool", text: "mcp__devcat__bot_screenshot http://localhost:5173/cart" },
];
/** The agents the demo's task has started: one is done, one works. */
const agentSteps = [
  { at: min(12), kind: "agent", text: "Find where the discount is read", agent: "g1" }, { at: min(12), kind: "tool", text: "Grep discount", agent: "g1" }, { at: min(11.6), kind: "output", text: "src/cart/Total.tsx:14\nsrc/cart/store.ts:3\nsrc/checkout/Summary.tsx:41", agent: "g1" },
  { at: min(11.2), kind: "text", text: "Three places read it. Only `store.ts` writes it.", agent: "g1" }, { at: min(11.1), kind: "agentEnd", text: "done", agent: "g1" },
  { at: min(5), kind: "agent", text: "Check the checkout page for the same problem", agent: "g2" }, { at: min(4), kind: "tool", text: "Read src/checkout/Summary.tsx", agent: "g2" },
];
/** The group chats; the last one is from before topics were set up. */
const t = (id: string, name: string, of: string[], at: number, x: object = {}) => ({ id, projectId: "p-shop", project: "Acme Shop", name, about: "", made: true, was: [], bots: of.map((b) => ({ id: b, name: me(b).name, computer: "" })), createdAt: min(9000), at: min(at), jobs: [] as string[], needs: 0, ...x });
const topics = [t("t-cart", "Checkout", ["b-mira", "b-otto"], 4, { about: "Paying: the cart, discounts, invoices", jobs: ["j-mira"] }), t("t-rel", "Release 2.4", ["b-otto", "b-juno"], 75, { needs: 1 }), t("t-stage", "Staging", ["b-juno", "b-mira"], 1700, { made: false }), t("t-old", "Look at the picture sizes of the product pages", ["b-mira", "b-otto"], 11, { made: false, jobs: ["j-mira"] })];
// (`?others`: two of its bots run on another computer)
if (typeof location !== "undefined" && new URLSearchParams(location.search).has("others")) topics[0].bots.push({ id: "b-juno", name: "Juno", computer: "" }, ...["Nora", "Nora-2"].map((name) => ({ id: "", name, computer: "Office Mac" })));
const inTopic: Record<string, [string, ReturnType<typeof it>][]> = {
  "t-cart": [
    ["admin-pshop", it("g1", 15, me("admin-pshop"), "task", handover.task, { to: "Mira", toId: "b-mira" }, "", "j11")],
    ["b-mira", it("m1", 15, me("admin-pshop"), "task", handover.task, { handover }, "", "j-mira")],
    ["b-mira", it("m2", 14, me("b-mira"), "say", "Understood: the discount has to survive a reload. I'll save it with the cart, add a test, and show you the page.", null, "", "j-mira")],
    ["b-otto", it("g4", 9, me("b-mira"), "task", "Look at my branch cart-discount: is saving it in local storage fine for guests too?", null, "", "j4")],
    ["b-otto", it("g5", 7, me("b-otto"), "text", "Yes, for guests too: nothing personal is in it. Clear it when the order is placed, or the next order starts with the old discount.", null, "", "j4")],
    ["b-mira", it("g6", 7, me("b-otto"), "text", "Yes, for guests too: nothing personal is in it. Clear it when the order is placed, or the next order starts with the old discount.", { about: "Look at my branch" }, "", "j-mira")],
    ["b-mira", it("g10", 6, you("phone"), "text", "Does either of you see the same in the wish list?", { msg: "u1" }, "", "j-mira")], ["b-otto", it("g11", 6, you("phone"), "text", "Does either of you see the same in the wish list?", { msg: "u1" }, "", "j4")],
    ["b-otto", it("g12", 5, me("b-otto"), "text", "I looked: the wish list keeps its discount too long as well. Mira, that fits in your branch.", { msg: "b1", to: ["Mira"] }, "", "j4")], ["b-mira", it("g13", 5, me("b-otto"), "text", "I looked: the wish list keeps its discount too long as well. Mira, that fits in your branch.", { msg: "b1", to: ["Mira"] }, "", "j-mira")],
    ["b-mira", it("m3", 4, me("b-mira"), "file", "The cart after a reload: the discount is still there.", { file: "shot.png", name: "screenshot.png", size: 48213, image: true }, "", "j-mira")],
  ],
  "t-rel": [["b-otto", it("g7", 80, me("admin-pshop"), "task", "Review #219 and merge it when it's fine", null, "", "j5")], ["b-otto", chats["b-otto"][0]], ["b-otto", chats["b-otto"][1]]],
  "t-stage": [["b-juno", it("g8", 1701, me("b-mira"), "task", "Is the new menu live on staging?", null, "", "j8")], ["b-juno", it("g9", 1700, me("b-juno"), "text", "Yes, since 9:40. Two links in it lead to a 404: /sale and /gifts.", null, "", "j8")]],
};
/** What waits for an answer, and the topic it was asked in. `?old47`: as from DevCat 0.47, which doesn't say. */
const waiting = () => Object.entries(chats).flatMap(([bot, list]) => list.filter((i) => i.state === "open").map((item) => ({ bot, topic: Object.entries(inTopic).find(([, l]) => l.some(([, x]) => x === item))?.[0] ?? null, item }))).sort((a, b) => a.item.at - b.item.at);
const OLD47 = typeof location !== "undefined" && new URLSearchParams(location.search).has("old47");
for (const w of waiting()) if (w.topic) w.item.data = { ...(w.item.data as object), topic: w.topic };
const needs = () => { const all = waiting(); bots.forEach((x) => { x.needs = all.filter((w) => w.bot === x.id).length; if (x.status === "asks" && !x.needs) x.status = "idle"; if (x.status === "idle" && x.needs) x.status = "asks"; }); topics.forEach((x) => { x.needs = all.filter((w) => w.topic === x.id).length; }); };
const settings = { notify: "all", notifyBots: {} as Record<string, string>, keepAlive: true };

/** A picture to show: a small cart page. */
function shot(): string {
  if (typeof document === "undefined") return "";
  const c = document.createElement("canvas");
  c.width = 960; c.height = 520;
  const g = c.getContext("2d")!;
  g.fillStyle = "#fff"; g.fillRect(0, 0, 960, 520);
  g.fillStyle = "#14532d"; g.fillRect(0, 0, 960, 56);
  g.fillStyle = "#fff"; g.font = "600 22px sans-serif"; g.fillText("Acme Shop", 28, 36);
  g.fillStyle = "#111"; g.font = "600 26px sans-serif"; g.fillText("Your cart", 28, 108);
  g.font = "17px sans-serif";
  [["Blue mug", "2 × $12.00", "$24.00"], ["Desk lamp", "1 × $49.00", "$49.00"], ["Discount SPRING", "", "-$7.30"]].forEach((r, i) => { const y = 160 + i * 52; g.fillStyle = i === 2 ? "#15803d" : "#111"; g.fillText(r[0], 28, y); g.fillText(r[1], 420, y); g.fillText(r[2], 820, y); g.fillStyle = "#e5e7eb"; g.fillRect(28, y + 18, 904, 1); });
  g.fillStyle = "#111"; g.font = "600 21px sans-serif"; g.fillText("Total", 28, 340); g.fillText("$65.70", 820, 340);
  g.fillStyle = "#15803d"; g.fillRect(760, 380, 172, 46); g.fillStyle = "#fff"; g.font = "600 17px sans-serif"; g.fillText("Check out", 806, 409);
  return c.toDataURL("image/png").split(",")[1];
}

const SILENT = typeof location !== "undefined" && new URLSearchParams(location.search).has("silent");
const MUTE = typeof location !== "undefined" && new URLSearchParams(location.search).has("mute");
/** `?mute`: as on a computer with DevCat 0.46.0, which doesn't tell what its bots do. */
export function demoBots(cmd: string, a: Record<string, unknown>, tell: Emit): unknown {
  const emit: Emit = MUTE ? () => {} : tell;
  const say = (b: string, item: unknown) => emit("bots-event", { type: "item", bot: b, item });
  const id = String(a.bot ?? "");
  const b = bots.find((x) => x.id === id) as (typeof bots)[0] & Record<string, unknown> | undefined;
  switch (cmd) {
    case "state": needs(); return { ...(!OLD47 && { waiting: waiting() }), bots: bots.map((x) => ({ ...x })), jobs, topics: topics.map((x) => ({ ...x })), limits: {}, settings: { ...settings }, passes: !OLD47, others: typeof location !== "undefined" && new URLSearchParams(location.search).has("others") ? [{ computer: "", name: "Office Mac", bots: [{ name: "Admin", role: "", project: "Acme Shop", status: "idle", admin: true }, { name: "Juno", role: "Nightly checks", project: "Acme Shop", status: "working", admin: false }], heardAt: NOW, waiting: 0 }] : SILENT ? [{ computer: "mac", name: "", bots: [{ id: "b-otto", name: "Otto", role: "Reviews every open pull request", project: "Acme Shop", status: "idle", admin: false }], heardAt: NOW, waiting: 0 }] : [], keptAlive: true, running: true, version: "demo" };
    case "chat": return { items: a.before ? [] : [...(chats[id] ?? [])], more: false };
    case "log": return { job: jobs.find((j) => j.id === a.job) ?? jobs[0], steps: a.job === "j-mira" ? [...steps, ...agentSteps].sort((x, y) => x.at - y.at) : steps, total: steps.length, session: { id: "demo", folder: "/tmp/devcat-demo/storefront" } };
    case "topic": return { items: a.before ? [] : (inTopic[String(a.topic)] ?? []).map(([bot, item]) => ({ bot, item })), more: false };
    case "topic_save": {
      const had = topics.find((y) => y.id === a.topic);
      const x = had ?? t(`t${Date.now()}`, "", [], 0, { at: Date.now() });
      Object.assign(x, { name: a.name, about: a.about, bots: a.bots, made: true });
      if (!had) { topics.unshift(x); inTopic[x.id] = []; }
      emit("bots-event", { type: "state" }); return x.id;
    }
    case "topic_delete": topics.splice(topics.findIndex((y) => y.id === a.topic), 1); emit("bots-event", { type: "state" }); return null;
    case "delete": bots.splice(bots.findIndex((x) => x.id === id), 1); topics.forEach((x) => { x.bots = x.bots.filter((m) => m.id !== id); }); emit("bots-event", { type: "state" }); return null;
    case "hand_over": { const c = a.chat as { task: string; agent: string; title: string }; const mine = { ...it(`s${Date.now()}`, 0, you(), "text", c.task || "Go on with this from where the chat stops.", { handed: { agent: c.agent, title: c.title, file: "x.md" } }), at: Date.now() }; (chats[id] ??= []).push(mine); say(id, mine); return null; }
    case "file": return { data: a.file === "shot.png" ? shot() : "" };
    case "send": {
      if (Array.isArray(a.to)) {
        const names = a.to as string[], admin = "admin-pshop", at = Date.now();
        const put = (item: ReturnType<typeof it>) => { inTopic[String(a.topic)]?.push([admin, item]); say(admin, item); };
        put({ ...it(`s${at}`, 0, you(), "text", String(a.text), { msg: a.all ?? `m${at}`, to: names, passed: true }), at });
        names.forEach((n, k) => setTimeout(() => put({ ...it(`p${at}${n}`, 0, { ...me("b-mira"), id: "", name: `${n} on Office Mac` }, "text", "Half of it is done. I'll write here when the rest is.", { about: String(a.text), passed: true }), at: Date.now() }), 1500 + k * 600));
        return null;
      }
      const mine = { ...it(`s${Date.now()}`, 0, you(), "text", String(a.text), a.all ? { msg: a.all } : null), id: `s${Date.now()}${id}`, at: Date.now() };
      (chats[id] ??= []).push(mine); if (a.topic) inTopic[String(a.topic)]?.push([id, mine]); say(id, mine);
      setTimeout(() => { const r = { ...it(`r${Date.now()}`, 0, me(id), "text", "On it. I'll write here when it's done."), id: `r${Date.now()}${id}`, at: Date.now() }; chats[id].push(r); if (a.topic) inTopic[String(a.topic)]?.push([id, r]); say(id, r); }, 900);
      return null;
    }
    case "answer": {
      const i = chats[id]?.find((x) => x.id === a.item);
      const d = a.answer as { decision?: string };
      if (i) { i.state = d.decision ? ({ deny: "denied", cancel: "cancelled" }[d.decision] ?? "allowed") : "answered"; i.data = { ...(i.data as object), answer: d, answeredBy: "app" }; say(id, { ...i }); emit("bots-event", { type: "state" }); }
      return null;
    }
    case "admin": return bots[0];
    case "set": if (b) Object.assign(b, a.patch); emit("bots-event", { type: "state" }); return null;
    case "remind": if (b) b.telegram = { ...b.telegram, remind: a.remind as typeof tg.remind }; emit("bots-event", { type: "state" }); return null;
    case "pause": if (b) { b.paused = !!a.paused; b.status = a.paused ? "paused" : "idle"; } emit("bots-event", { type: "state" }); return null;
    case "settings": Object.assign(settings, a.patch); emit("bots-event", { type: "state" }); return null;
    case "notify": Object.assign(settings, a); emit("bots-event", { type: "state" }); return null;
    case "change": if (b) Object.assign(b, a.told); emit("bots-event", { type: "state" }); return b?.history ?? [];
    case "find": return [{ label: "com.example.support-bot", path: "", command: "/bin/sh /Users/demo/bots/support/run.sh", folder: "/Users/demo/bots/support", variables: ["TELEGRAM_BOT_TOKEN"], ruleFiles: ["/Users/demo/bots/support/CLAUDE.md"], running: true, known: false }];
    default: return null;
  }
}
