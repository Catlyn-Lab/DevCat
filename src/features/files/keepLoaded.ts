// Which file tabs keep their content loaded. Every tab stays mounted while it's hidden, and a file's
// content can be big (an editor, a PDF, an HTML page with up to 40 MB of inlined images), so with
// many of them open the window only grows. The ones not shown for longest are unloaded: the tab stays
// where it is and reads its file again when it's shown. Never one with unsaved edits.

/** File tabs loaded at the same time. */
export const MAX_FILES = 20;
/** Of those, HTML pages (each a page of its own, scripts and timers included). */
export const MAX_HTML = 5;

export interface FileTab { id: string; html: boolean; dirty: boolean; visible: boolean }

/** The tabs to unload, sorted. `order`: tab ids, the last shown first. */
export function toUnload(tabs: FileTab[], order: string[]): string[] {
  const rank = new Map(order.map((id, i) => [id, i]));
  const at = (t: FileTab) => rank.get(t.id) ?? Infinity;
  const out = new Set<string>();
  const trim = (group: FileTab[], max: number) => {
    const loaded = group.filter((t) => !out.has(t.id));
    const oldestFirst = loaded.filter((t) => !t.dirty && !t.visible).sort((a, b) => (at(a) === at(b) ? 0 : at(b) - at(a)));
    for (const t of oldestFirst.slice(0, Math.max(0, loaded.length - max))) out.add(t.id);
  };
  trim(tabs.filter((t) => t.html), MAX_HTML);
  trim(tabs, MAX_FILES);
  return [...out].sort();
}
