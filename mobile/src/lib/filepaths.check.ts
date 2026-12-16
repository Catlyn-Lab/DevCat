// `pnpm mobile:check-paths`: which text in a chat is a file path, and how a relative one is resolved.
import { asPath, linkPaths, resolvePath } from "./filepaths.ts";

function eq(a: unknown, b: unknown, what: string) {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${what}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
}

eq(asPath("/home/a/b.ts"), "/home/a/b.ts", "absolute");
eq(asPath("C:\\proj\\src\\a.tsx"), "C:\\proj\\src\\a.tsx", "windows");
eq(asPath("src/a.ts:12:3"), "src/a.ts", "line and column");
eq(asPath("./a/b.md"), "./a/b.md", "dot");
eq(asPath("console.log"), null, "method");
eq(asPath("README.md"), null, "bare name");
eq(asPath("example.com/page.html"), null, "web address");
eq(asPath("a b/c.ts"), null, "space");
eq(asPath("v1.2"), null, "version");

eq(resolvePath("/x/y.ts", "/proj"), "/x/y.ts", "absolute stays");
eq(resolvePath("src/a.ts", "/proj/"), "/proj/src/a.ts", "relative");
eq(resolvePath("./src/../b.ts", "/proj"), "/proj/b.ts", "dots");
eq(resolvePath("src/a.ts", "C:\\proj"), "C:\\proj\\src\\a.ts", "windows cwd");
eq(resolvePath("src/a.ts", ""), "src/a.ts", "no cwd");

eq(linkPaths("see src/a.ts, and /x/y.md."), "see [src/a.ts](devcat-file:src/a.ts), and [/x/y.md](devcat-file:/x/y.md).", "plain text");
eq(linkPaths("`src/a.ts` and [src/b.ts](http://e.com) https://e.com/a/b.html"), "`src/a.ts` and [src/b.ts](http://e.com) https://e.com/a/b.html", "code, links and urls stay");
eq(linkPaths("```\nsrc/a.ts\n```\nsrc/c.ts"), "```\nsrc/a.ts\n```\n[src/c.ts](devcat-file:src/c.ts)", "fenced");
eq(linkPaths("a src/a.ts:12 b"), "a [src/a.ts:12](devcat-file:src/a.ts:12) b", "line number");
eq(linkPaths("[open](src/a.ts) and [x](devcat-file:%E0)"), "[open](src/a.ts) and [x](devcat-file:%E0)", "a whole link stays");
eq(linkPaths("para\n\n    src/a.ts\n    src/b.ts\n\nsrc/c.ts"), "para\n\n    src/a.ts\n    src/b.ts\n\n[src/c.ts](devcat-file:src/c.ts)", "indented code");
eq(linkPaths("- item\n    - see src/a.ts"), "- item\n    - see [src/a.ts](devcat-file:src/a.ts)", "nested list item is not code");
eq(linkPaths("x\n\n\tsrc/a.ts"), "x\n\n\tsrc/a.ts", "tab code");
eq(resolvePath("~/a/b.ts", "/proj"), "~/a/b.ts", "home stays");
eq(resolvePath("~", "/proj"), "~", "bare home stays");
eq(asPath("~/a/b.ts"), "~/a/b.ts", "home is a path");
console.log("filepaths ok");
