// Run: pnpm mobile:check-links
import { appPlace, parsePlace, routesOf } from "./links.ts";

const assert = {
  equal(a: unknown, b: unknown) { if (a !== b) throw new Error(`${JSON.stringify(a)} isn't ${JSON.stringify(b)}`); },
  deepEqual(a: unknown, b: unknown) { const s = (x: unknown) => JSON.stringify(x, x && typeof x === "object" ? Object.keys(x).sort() : undefined); assert.equal(s(a), s(b)); },
};
const last = <T,>(l: T[] | null) => l![l!.length - 1];

const page = "https://example.github.io/DevCat/open.html#host=abc&kind=bot&botId=b-1&item=i%201%26x%3D2&topic=t1";
const p = parsePlace(page)!;
assert.deepEqual(p, { host: "abc", kind: "bot", botId: "b-1", item: "i 1&x=2", topic: "t1" });
// the app's own link says the same, and so does the browser version's address
assert.deepEqual(parsePlace(appPlace(p)), p);
assert.deepEqual(parsePlace(page.replace("open.html", "")), p);
// a topic opens its group chat, else the bot's own
assert.deepEqual(last(routesOf(p)), { s: "botroom", topic: "t1", item: "i 1&x=2", botId: "b-1" });
assert.deepEqual(last(routesOf({ ...p, topic: undefined })), { s: "botchat", botId: "b-1", item: "i 1&x=2" });
// what waits for an answer opens there
assert.deepEqual(last(routesOf(parsePlace(`${page}&tab=review`)!)), { s: "botroom", topic: "t1", item: "i 1&x=2", botId: "b-1", tab: "review" });
assert.deepEqual(last(routesOf({ kind: "bot", botId: "b-1", tab: "other" })), { s: "botchat", botId: "b-1", item: undefined });
assert.deepEqual(last(routesOf({ kind: "terminal", ptyId: "T" })), { s: "terminal", id: "T" });
assert.equal(routesOf({ kind: "chat", sessionId: "s" }), null);
assert.equal(routesOf({ kind: "later" }), null);
// links that older computers sent
const old = "https://example.github.io/DevCat/#chat=s1&host=abc&cwd=%2Fw%2Fweb&provider=p";
assert.deepEqual(parsePlace(old), { host: "abc", kind: "chat", sessionId: "s1", cwd: "/w/web", providerId: "p" });
assert.equal(parsePlace(old.replace("https://example.github.io/DevCat/#", "devcat://chat?"))!.sessionId, "s1");
// a pairing link and anything else aren't places
assert.equal(parsePlace(`devcat://pair?id=${"a".repeat(64)}&code=1&host=x&kind=bot`), null);
assert.equal(parsePlace(`https://x.y/#id=${"a".repeat(64)}&code=1`), null);
assert.equal(parsePlace("https://x.y/"), null);
console.log("links: ok");
