// Checks for copying a file to another computer's paste folder:
//   node --experimental-strip-types --test scripts/remote-upload.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { PIECE, joinRemote, toB64, uploadName, uploadToComputer } from "../src/features/terminal/remoteUpload.ts";

const blob = (bytes) => new Blob([bytes]);
const fake = (dir, fail) => {
  const calls = [];
  const call = async (cmd, args = {}) => {
    calls.push([cmd, args]);
    if (cmd === "paste_dir") return dir;
    if (fail && cmd === "fs_upload" && fail(args)) throw "This device has read-only access.";
    return null;
  };
  return { calls, call };
};

test("names are safe and time stamped", () => {
  const t = new Date("2026-12-14T10:15:00Z");
  assert.equal(uploadName("photo.png", t), "20261214-101500-photo.png");
  assert.equal(uploadName("../a/b\\c.txt", t), "20261214-101500-_a_b_c.txt");
  assert.equal(uploadName("", t), "20261214-101500-file");
  assert.ok(uploadName("x".repeat(400) + ".png", t).length <= 255);
});

test("the path uses the other computer's separator", () => {
  assert.equal(joinRemote("/tmp/devcat-paste", "a.png"), "/tmp/devcat-paste/a.png");
  assert.equal(joinRemote("C:\\Users\\me\\AppData\\Local\\Temp\\devcat-paste\\", "a.png"), "C:\\Users\\me\\AppData\\Local\\Temp\\devcat-paste\\a.png");
});

test("a small file goes in one piece, done, and the remote path comes back", async () => {
  const { calls, call } = fake("/tmp/devcat-paste");
  const path = await uploadToComputer(call, blob(new Uint8Array([104, 105])), "hi.txt", undefined, new Date("2026-12-14T10:15:00Z"));
  assert.equal(path, "/tmp/devcat-paste/20261214-101500-hi.txt");
  assert.deepEqual(calls.map((c) => c[0]), ["paste_dir", "fs_upload"]);
  assert.deepEqual(calls[1][1], { dir: "/tmp/devcat-paste", name: "20261214-101500-hi.txt", offset: 0, data: toB64(new Uint8Array([104, 105])), done: true, overwrite: false });
});

test("a big file goes in order in pieces; only the last is done; progress is reported", async () => {
  const { calls, call } = fake("/p");
  const seen = [];
  await uploadToComputer(call, blob(new Uint8Array(PIECE * 2 + 5)), "big.bin", (d, t) => seen.push([d, t]));
  const ups = calls.filter((c) => c[0] === "fs_upload").map((c) => c[1]);
  assert.deepEqual(ups.map((u) => [u.offset, u.done]), [[0, false], [PIECE, false], [PIECE * 2, true]]);
  assert.deepEqual(seen.at(-1), [PIECE * 2 + 5, PIECE * 2 + 5]);
});

test("a refusal reaches the caller; a started upload is cancelled", async () => {
  const a = fake("/p", () => true);
  await assert.rejects(uploadToComputer(a.call, blob(new Uint8Array(10)), "a.txt"), /read-only/);
  assert.ok(!a.calls.some((c) => c[0] === "fs_upload_cancel"), "nothing was written yet");
  const b = fake("/p", (args) => args.offset > 0);
  await assert.rejects(uploadToComputer(b.call, blob(new Uint8Array(PIECE + 1)), "a.bin"), /read-only/);
  assert.ok(b.calls.some((c) => c[0] === "fs_upload_cancel"));
});
