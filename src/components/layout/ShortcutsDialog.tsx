// The window's keyboard shortcuts, in one list (Settings → Keyboard shortcuts). The DevCat Agent chat
// keeps its own list by its composer.
import { create } from "zustand";
import { SPLIT_DOWN_SHORTCUT, SPLIT_RIGHT_SHORTCUT } from "../../lib/paneKeys";
import { IS_MAC, NEW_WINDOW_SHORTCUT } from "../../lib/windows";
import { Dialog } from "../ui";

const useShortcuts = create(() => ({ open: false }));
export const openShortcuts = () => useShortcuts.setState({ open: true });

const MOD = IS_MAC ? "⌘" : "Ctrl+";
const SHIFT = IS_MAC ? "⇧" : "Shift+";
const VIEW = IS_MAC ? "⌥⇧⌘" : "Ctrl+Alt+Shift+";

const GROUPS: [string, [string, string][]][] = [
  ["Window", [
    [`${MOD}P`, "Go to file"],
    [`${MOD}B`, "Show or hide the sidebar"],
    [NEW_WINDOW_SHORTCUT, "New window"],
    [`${MOD}= / ${MOD}- / ${MOD}0`, "Zoom in, out, reset (in a terminal: its font size)"],
  ]],
  ["Tabs", [
    [`${MOD}W`, "Close the tab"],
    [`Ctrl+Tab / Ctrl+${SHIFT}Tab`, "Next or previous tab"],
    [`${MOD}1 – ${MOD}9`, "Go to tab 1 to 8, or the last one (9)"],
    ...(IS_MAC ? [["⇧⌘W", "Close the window"] as [string, string]] : []),
    [`${MOD}${SHIFT}T`, "Reopen the closed tab"],
    [`${MOD}${SHIFT}J`, "Go to the tab that needs you"],
  ]],
  ["Panes", [
    [SPLIT_RIGHT_SHORTCUT, "Split right"],
    [SPLIT_DOWN_SHORTCUT, "Split down"],
    [`${VIEW}arrows`, "Move to the pane beside"],
  ]],
  ["AI workspace", [
    [`${VIEW}1 / 2 / 3`, "Chat, Diff, Code Review or Trace"],
    [`${VIEW}T`, "New terminal in the folder"],
  ]],
  ["Queries and tables", [
    [`${MOD}Enter`, "Run the statement"],
    [`${MOD}${SHIFT}Enter`, "Run all"],
    [`${MOD}E`, "Explain the statement"],
    [`${MOD}S`, "Save the query or file"],
    [`${MOD}F`, "Find in the results"],
    [`F5 / ${MOD}R`, "Refresh a table or the connection tree"],
  ]],
];

export function ShortcutsDialog() {
  const open = useShortcuts((s) => s.open);
  return (
    <Dialog open={open} onClose={() => useShortcuts.setState({ open: false })} title="Keyboard shortcuts" width={460}>
      {GROUPS.map(([group, rows]) => (
        <div key={group} className="mb-3 last:mb-0">
          <div className="mb-1 text-[11px] font-semibold tracking-wider text-muted uppercase">{group}</div>
          {rows.map(([keys, what]) => (
            <div key={what} className="flex items-baseline justify-between gap-4 py-0.5 text-[12.5px]">
              <span>{what}</span><kbd className="shrink-0 font-mono text-[11.5px] text-muted">{keys}</kbd>
            </div>
          ))}
        </div>
      ))}
    </Dialog>
  );
}
