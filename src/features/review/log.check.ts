// Runs in plain node: node --experimental-strip-types src/features/review/log.check.ts
import { EMPTY, merge, shortUrl, shownConsole, shownNetwork, size, statusText } from "./log.ts";

const assert = {
  equal(a: unknown, b: unknown) { if (a !== b) throw new Error(`${JSON.stringify(a)} is not ${JSON.stringify(b)}`); },
  deepEqual(a: unknown, b: unknown) { this.equal(JSON.stringify(a), JSON.stringify(b)); },
};

const c = (id: number, level: string, text = `t${id}`, at: string | null = null) => ({ id, section: 1, level, text, at, time: 0 }) as never;
const r = (id: number, url: string, failed = false) => ({ id, section: 1, kind: "fetch", method: "GET", url, status: failed ? 500 : 200, ms: 1, size: 1, mime: null, time: 0, error: null, failed }) as never;

const a = merge(EMPTY, { console: [c(1, "log"), c(3, "error")], network: [r(2, "/x")], last: 3 });
assert.deepEqual([a.console.length, a.network.length, a.last], [2, 1, 3]);
// two overlapping answers: nothing twice, and a late one changes nothing
const b = merge(a, { console: [c(3, "error"), c(4, "warn", "Slow", "src/a.ts:1")], network: [], last: 4 });
assert.deepEqual(b.console.map((e) => e.id), [1, 3, 4]);
assert.equal(b.network, a.network);
assert.equal(merge(b, { console: [c(1, "log")], network: [], last: 1 }).last, 4);
const many = merge(b, { console: Array.from({ length: 600 }, (_, i) => c(10 + i, "log")), network: [], last: 609 });
assert.deepEqual([many.console.length, many.console[many.console.length - 1].id], [500, 609]);

assert.deepEqual(shownConsole(b.console, "error", "").map((e) => e.id), [3]);
assert.deepEqual(shownConsole(b.console, "warn", "").map((e) => e.id), [3, 4]);
assert.deepEqual(shownConsole(b.console, "all", "A.TS").map((e) => e.id), [4]);
const net = [r(1, "http://a/login", true), r(2, "http://a/b")];
assert.equal(shownNetwork(net, true, "").length, 1);
assert.equal(shownNetwork(net, false, "LOGIN").length, 1);

assert.equal(shortUrl("http://localhost:1/a/b?c=1"), "/a/b?c=1");
assert.equal(shortUrl("http://localhost:1/"), "localhost:1");
assert.equal(shortUrl("nope"), "nope");
assert.equal(statusText({ status: 0, error: "canceled" }), "canceled");
assert.deepEqual([size(null), size(10), size(2048)], ["", "10 B", "2.0 KB"]);
console.log("review log: ok");
