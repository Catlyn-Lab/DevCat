// Checks for copying a file to another computer's paste folder:
//   node --experimental-strip-types --test scripts/remote-upload.test.mjs
import assert from "node:assert/strict";
import test from "node:test";
import { LOCAL_MAX, PIECE, bytesSource, cutBytes, joinRemote, localPathSource, toB64, uploadName, uploadToComputer } from "../src/features/terminal/remoteUpload.ts";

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

const T = new Date("2026-12-14T10:15:00Z");
const tags = () => { let n = 0; return () => `t${n++}`; };

test("names are safe, time stamped and carry a tag", () => {
  assert.equal(uploadName("photo.png", T, "ab12"), "20261214-101500-ab12-photo.png");
  assert.equal(uploadName("../a/b\\c.txt", T, "ab12"), "20261214-101500-ab12-_a_b_c.txt");
  assert.equal(uploadName("", T, "ab12"), "20261214-101500-ab12-file");
  assert.notEqual(uploadName("x.png", T), uploadName("x.png", T));
  assert.ok(uploadName("x".repeat(400) + ".png", T).length <= 255);
});

test("only letters, digits, dot, underscore and dash stay: no shell syntax in a name", () => {
  assert.equal(uploadName("a$(rm -rf ~)`id`;b&c'd\"e f.png", T, "ab12"), "20261214-101500-ab12-a__rm_-rf____id__b_c_d_e_f.png");
});

test("a long CJK name is cut by UTF-8 bytes at a character boundary", () => {
  const cjk = "\u6587\u4ef6".repeat(200); // 3 bytes each
  const cut = cutBytes(cjk, 200);
  assert.equal(new TextEncoder().encode(cut).length, 198);
  assert.equal(cut, [...cut].join(""));
  assert.ok(!cut.includes("\ufffd"));
  assert.equal(cutBytes("a\u{1F600}b", 5), "a\u{1F600}");
  assert.equal(cutBytes("a\u{1F600}b", 4), "a");
  const n = uploadName(cjk + ".png", T);
  assert.ok(new TextEncoder().encode(n).length <= 255);
});

test("the path uses the other computer's separator", () => {
  assert.equal(joinRemote("/tmp/devcat-paste", "a.png"), "/tmp/devcat-paste/a.png");
  assert.equal(joinRemote("C:\\Users\\me\\AppData\\Local\\Temp\\devcat-paste\\", "a.png"), "C:\\Users\\me\\AppData\\Local\\Temp\\devcat-paste\\a.png");
});

test("a small file goes in one piece, done, and the remote path comes back", async () => {
  const { calls, call } = fake("/tmp/devcat-paste");
  const path = await uploadToComputer(call, blob(new Uint8Array([104, 105])), "hi.txt", undefined, T, tags());
  assert.equal(path, "/tmp/devcat-paste/20261214-101500-t0-hi.txt");
  assert.deepEqual(calls.map((c) => c[0]), ["paste_dir", "fs_upload"]);
  assert.deepEqual(calls[1][1], { dir: "/tmp/devcat-paste", name: "20261214-101500-t0-hi.txt", offset: 0, data: toB64(new Uint8Array([104, 105])), done: true, overwrite: false });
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
  assert.ok(a.calls.some((c) => c[0] === "fs_upload_cancel"), "the first piece failing also cancels");
  const b = fake("/p", (args) => args.offset > 0);
  await assert.rejects(uploadToComputer(b.call, blob(new Uint8Array(PIECE + 1)), "a.bin"), /read-only/);
  assert.ok(b.calls.some((c) => c[0] === "fs_upload_cancel"));
});

test("a file dragged from the Files tree is read by path in pieces and sent like any other", async () => {
  const data = new Uint8Array(PIECE + 3).map((_, i) => i % 251);
  const reads = [];
  const read = async (path, offset, len) => {
    reads.push([path, offset, len]);
    if (path.startsWith("ssh://")) throw "That file is on another computer, not on this one";
    const part = data.subarray(offset, offset + len);
    return { data: toB64(part), size: data.length, eof: offset + part.length >= data.length };
  };
  await assert.rejects(localPathSource(read, "ssh://h/x"), /another computer/);
  const src = await localPathSource(read, "C:\\Users\\me\\My Docs\\report.pdf");
  assert.equal(src.name, "report.pdf");
  assert.equal(src.size, data.length);
  const { calls, call } = fake("/p");
  await uploadToComputer(call, src, "", undefined, T, tags());
  const ups = calls.filter((c) => c[0] === "fs_upload").map((c) => c[1]);
  assert.deepEqual(ups.map((u) => [u.name, u.offset, u.done]), [["20261214-101500-t0-report.pdf", 0, false], ["20261214-101500-t0-report.pdf", PIECE, true]]);
  assert.equal(ups[1].data, toB64(data.subarray(PIECE)));
});

test("two pastes in one second get two names", async () => {
  const { calls, call } = fake("/p");
  const a = await uploadToComputer(call, blob(new Uint8Array(1)), "x.png", undefined, T);
  const b = await uploadToComputer(call, blob(new Uint8Array(1)), "x.png", undefined, T);
  assert.notEqual(a, b);
  assert.equal(calls.filter((c) => c[0] === "fs_upload").length, 2);
});

test("a taken name is retried once with a new name, without a cancel", async () => {
  let n = 0;
  const calls = [];
  const call = async (cmd, args = {}) => {
    calls.push([cmd, args]);
    if (cmd === "paste_dir") return "/p";
    if (cmd === "fs_upload" && n++ === 0) throw "EXISTS: that name is taken";
    return null;
  };
  const path = await uploadToComputer(call, blob(new Uint8Array(3)), "a.png", undefined, T, tags());
  assert.equal(path, "/p/20261214-101500-t1-a.png");
  assert.ok(!calls.some((c) => c[0] === "fs_upload_cancel"));
  const again = async (cmd) => { if (cmd === "paste_dir") return "/p"; if (cmd === "fs_upload") throw "EXISTS: x"; return null; };
  await assert.rejects(uploadToComputer(again, blob(new Uint8Array(3)), "a.png", undefined, T, tags()), /EXISTS/);
});

test("a file over the limit is refused before anything is sent", async () => {
  const { calls, call } = fake("/p");
  await assert.rejects(uploadToComputer(call, { name: "big.iso", size: LOCAL_MAX + 1, slice: () => ({ arrayBuffer: async () => new ArrayBuffer(0) }) }, "big.iso"), /too large/);
  assert.equal(calls.length, 0);
});

test("clipboard bytes are a source", async () => {
  const src = bytesSource("pasted.png", toB64(new Uint8Array([1, 2, 3, 4])));
  assert.equal(src.size, 4);
  assert.deepEqual([...new Uint8Array(await src.slice(1, 3).arrayBuffer())], [2, 3]);
});
