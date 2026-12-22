// The color of an AI chat tab (#283): the tint under its title, and the "Tab color" menu.
import { Check, Palette } from "lucide-react";
import { useEffect } from "react";
import type { MenuItem } from "../connections/ContextMenu";
import type { Tab } from "../../tabs/types";
import { useTabActivity } from "./activity";
import { followSession, useClaude } from "./store";
import { TAB_COLORS, TINT, colorOf, tabColor } from "./tabColors";
import { adoptTabColor, setTabColor, useTabColors } from "./tabColorsStore";

/** The session a chat tab is on: a terminal agent's (it can move on under the tab), else the one
 *  saved on the tab (DevCat Agent). */
function sessionOf(tab: Tab, claude: ReturnType<typeof useClaude.getState>): string | null {
  const t = claude.tabs[tab.id];
  if (t && (t.isClaude || t.isCursor)) return t.sessionId;
  return tab.type === "claude" ? tab.sessionId ?? null : null;
}

/** Behind the tab's content (the tab is `isolate`): nothing for a tab without a color. */
export function TabTint({ tab, active }: { tab: Tab; active: boolean }) {
  const sessionId = useClaude((s) => sessionOf(tab, s));
  const color = tabColor(useTabColors((c) => colorOf(c, tab.id, sessionId)));
  useEffect(() => { if (sessionId) adoptTabColor(tab, sessionId); }, [tab.id, sessionId]);
  const { working } = useTabActivity(tab.id);
  useEffect(() => { if (color) void followSession(tab.id); }, [tab.id, working]);
  if (!color) return null;
  return <span data-tint={color.id} aria-hidden className="pointer-events-none absolute inset-0 -z-10" style={{ background: `color-mix(in srgb, ${color.hex} ${active ? TINT.active : TINT.inactive}%, transparent)` }} />;
}

const swatch = (hex: string, on: boolean) => (
  <span className="flex size-3.5 items-center justify-center rounded-full" style={{ background: hex }}>{on && <Check className="size-2.5 text-white" strokeWidth={4} />}</span>
);

export function tabColorMenu(tab: Tab): MenuItem {
  const sessionId = sessionOf(tab, useClaude.getState());
  const now = colorOf(useTabColors.getState(), tab.id, sessionId);
  return {
    label: "Tab color",
    icon: <Palette className="size-3.5" />,
    submenu: [
      ...TAB_COLORS.map((c): MenuItem => ({ label: c.name, icon: swatch(c.hex, c.id === now), onClick: () => setTabColor(tab, sessionId, c.id) })),
      "separator",
      { label: "No color", icon: <span className="size-3.5 rounded-full border border-line" />, disabled: !now, onClick: () => setTabColor(tab, sessionId, null) },
    ],
  };
}
