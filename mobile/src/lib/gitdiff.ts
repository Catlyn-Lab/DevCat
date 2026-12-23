// A unified diff of one file (`git_file_diff`) as rows to draw.

export interface DiffRow {
  kind: "add" | "del" | "same" | "hunk" | "note";
  text: string;
  /** The line's number in the file: the new one, or for a removed line the old one. */
  line?: number;
}

export function diffRows(diff: string): DiffRow[] {
  const rows: DiffRow[] = [];
  let before = 0, after = 0;
  // lines left in this part: a removed "-- x" looks like the file header "--- x"
  let dels = 0, adds = 0;
  const lines = diff.split("\n");
  if (lines[lines.length - 1] === "") lines.pop();
  for (const l of lines) {
    if (dels > 0 || adds > 0) {
      const text = l.slice(1);
      if (l[0] === "+") { rows.push({ kind: "add", text, line: after++ }); adds--; continue; }
      if (l[0] === "-") { rows.push({ kind: "del", text, line: before++ }); dels--; continue; }
      if (l[0] === " " || l === "") { rows.push({ kind: "same", text, line: after++ }); before++; dels--; adds--; continue; }
    }
    const h = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@ ?(.*)$/.exec(l);
    if (h) {
      before = Number(h[1]); after = Number(h[3]);
      dels = Number(h[2] ?? 1); adds = Number(h[4] ?? 1);
      rows.push({ kind: "hunk", text: h[5] ?? "" });
    } else if (l.startsWith("\\ ")) rows.push({ kind: "note", text: "No line break at the end of the file" });
    else if (/^Binary files .* differ$/.test(l)) rows.push({ kind: "note", text: "A binary file: its changes can't be shown." });
    else if (/^(old|new) mode /.test(l)) rows.push({ kind: "note", text: l.replace("mode", "permissions") });
  }
  return rows;
}
