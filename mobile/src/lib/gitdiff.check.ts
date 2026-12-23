// `pnpm mobile:check-diff`: git's diff of one file becomes rows.
import { diffRows } from "./gitdiff.ts";

function eq(a: unknown, b: unknown, what: string) {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${what}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
}
const short = (diff: string) => diffRows(diff).map((r) => [r.kind, r.line ?? null, r.text]);

eq(short([
  "diff --git a/q.sql b/q.sql", "index 1..2 100644", "--- a/q.sql", "+++ b/q.sql",
  "@@ -10,4 +10,4 @@ create table", " a", "--- old comment", "+++ new comment", " b", " ",
  "@@ -40 +40,2 @@", "-x", "+y", "+z", "\\ No newline at end of file", "",
].join("\n")), [
  ["hunk", null, "create table"], ["same", 10, "a"], ["del", 11, "-- old comment"], ["add", 11, "++ new comment"], ["same", 12, "b"], ["same", 13, ""],
  ["hunk", null, ""], ["del", 40, "x"], ["add", 40, "y"], ["add", 41, "z"], ["note", null, "No line break at the end of the file"],
], "two parts, lines that look like headers");
eq(short("diff --git a/n b/n\nnew file mode 100644\n--- /dev/null\n+++ b/n\n@@ -0,0 +1 @@\n+one\n"), [["hunk", null, ""], ["add", 1, "one"]], "a new file");
eq(short("diff --git a/i.png b/i.png\nindex 1..2 100644\nBinary files a/i.png and b/i.png differ\n"), [["note", null, "A binary file: its changes can't be shown."]], "a binary file");
eq(short("diff --git a/r b/r\nold mode 100644\nnew mode 100755\n"), [["note", null, "old permissions 100644"], ["note", null, "new permissions 100755"]], "only the permissions");
eq(short("diff --git a/a b/b\nsimilarity index 100%\nrename from a\nrename to b\n"), [], "only the name");

console.log("Git diff rows OK");
