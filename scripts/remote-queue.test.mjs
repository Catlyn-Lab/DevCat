// Checks for the ordered write queue and reconnect helpers of terminals on another computer:
//   node --experimental-strip-types --test scripts/remote-queue.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { MAX_JOIN, WriteQueue, backoffMs, missedTail } from "../src/features/terminal/remoteQueue.ts";

/** A slow link: every call is answered after `ms`, and calls may overlap (as the other computer
 *  runs them in tasks of their own) so a second call in flight could arrive first. */
function link(ms = 5) {
  const calls = [];
  let inflight = 0, maxInflight = 0;
  const send = async (id, data) => {
    inflight++;
    maxInflight = Math.max(maxInflight, inflight);
    calls.push([id, data]);
    // later calls would overtake earlier ones if they were allowed to overlap
    await new Promise((r) => setTimeout(r, ms));
    inflight--;
  };
  return { calls, send, max: () => maxInflight };
}

test("keys arrive in order, one call in flight, joined while waiting", async () => {
  const l = link();
  const q = new WriteQueue(l.send);
  const all = [];
  for (const k of "hello world\r") all.push(q.write("T1", k));
  await Promise.all(all);
  assert.equal(l.max(), 1);
  assert.equal(l.calls.map((c) => c[1]).join(""), "hello world\r");
  // the first key goes at once; the other eleven wait and go as one call
  assert.deepEqual(l.calls.map((c) => c[1]), ["h", "ello world\r"]);
});

test("terminals don't wait for each other", async () => {
  const l = link(20);
  const q = new WriteQueue(l.send);
  await Promise.all([q.write("A", "a"), q.write("B", "b")]);
  assert.equal(l.max(), 2);
});

test("a 5,000 line paste arrives complete and in order, in bounded calls", async () => {
  const l = link(1);
  const q = new WriteQueue(l.send);
  const text = Array.from({ length: 5000 }, (_, i) => `line ${i}`).join("\n");
  const first = q.write("T1", "x");
  const paste = q.write("T1", text);
  const after = q.write("T1", "\r");
  await Promise.all([first, paste, after]);
  assert.equal(l.calls.map((c) => c[1]).join(""), "x" + text + "\r");
  assert.ok(l.calls.every((c) => c[1].length <= MAX_JOIN));
  assert.equal(l.max(), 1);
});

test("a split never lands inside a surrogate pair", async () => {
  const l = link(1);
  const q = new WriteQueue(l.send);
  const text = "a" + "😀".repeat(MAX_JOIN); // the boundary falls in the middle of a pair
  await q.write("T1", text);
  assert.equal(l.calls.map((c) => c[1]).join(""), text);
  for (const [, d] of l.calls) assert.ok(!(d.charCodeAt(d.length - 1) >= 0xd800 && d.charCodeAt(d.length - 1) <= 0xdbff));
});

test("a failed call fails what waited behind it, and the queue works again afterwards", async () => {
  let fail = true;
  const sent = [];
  const q = new WriteQueue(async (id, d) => {
    await new Promise((r) => setTimeout(r, 2));
    if (fail) throw new Error("offline");
    sent.push(d);
  });
  const a = q.write("T1", "a");
  const b = q.write("T1", "b");
  await assert.rejects(a, /offline/);
  await assert.rejects(b, /offline/);
  fail = false;
  await q.write("T1", "c");
  assert.deepEqual(sent, ["c"]);
});

test("clear rejects what is waiting", async () => {
  const l = link(10);
  const q = new WriteQueue(l.send);
  const a = q.write("T1", "a");
  const b = q.write("T1", "b");
  q.clear("T1");
  await assert.rejects(b);
  await a.catch(() => {});
});

test("reconnect delay: 1 s doubling to 30 s", () => {
  assert.deepEqual([0, 1, 2, 3, 4, 5, 6, 20].map(backoffMs), [1000, 2000, 4000, 8000, 16000, 30000, 30000, 30000]);
});

test("a re-attach shows only what was missed", () => {
  const snap = new TextEncoder().encode("0123456789"); // output bytes 90..100
  const text = (u) => new TextDecoder().decode(u);
  assert.equal(text(missedTail(snap, 100, 100)), "", "nothing missed");
  assert.equal(text(missedTail(snap, 100, 96)), "6789", "the last four bytes");
  assert.equal(missedTail(snap, 100, 80), null, "the scrollback doesn't reach back that far");
  assert.equal(missedTail(snap, 100, -1), null, "nothing seen yet: the whole snapshot");
});
