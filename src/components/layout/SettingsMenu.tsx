// Title bar: the phone (pairing) and keep-awake icons, then one Settings menu (appearance, AI memory,
// new window, review page, updates). The phone shows when it's on or a phone wants to pair; the cup, how long
// the computer is kept awake.
// Tickets have their own view in the left bar.
import clsx from "clsx";
import { AppWindow, ArrowUpCircle, Bot, Brain, Compass, FileDown, FileUp, Keyboard, MousePointerClick, Palette, Plug, Settings, Smartphone, SquareTerminal, Wand2 } from "lucide-react";
import { openSetup, startTour } from "../../features/onboarding/store";
import { openIntegrations } from "../../features/integrations/store";
import { openAppearance } from "../../features/appearance/AppearanceDialog";
import { useContextMenu, type MenuItem } from "../../features/connections/ContextMenu";
import { openManageProviders } from "../../features/claude/providers";
import { UsageChip } from "../../features/claude/usage";
import { KeepAwakeButton, useKeepAwake } from "../../features/keepawake/KeepAwakeButton";
import { openMemory } from "../../features/memory/MemoryDialog";
import { useMobile } from "../../features/mobile/store";
import { openReviewDialog } from "../../features/review/ReviewUrlDialog";
import { openTerminalHost } from "../../features/terminal/TerminalHostDialog";
import { openSetupExport, openSetupImport } from "../../features/setupTransfer/SetupTransferDialog";
import { useUpdate } from "../../features/update/store";
import { NEW_WINDOW_SHORTCUT, openNewWindow } from "../../lib/windows";
import { useConnections } from "../../store/connections";
import { openShortcuts } from "./ShortcutsDialog";

export function SettingsMenu() {
  const menu = useContextMenu();
  const keepAwake = useKeepAwake();
  const mobile = useMobile((s) => s.status);
  const phoneOn = !!(mobile?.settings.enabled && mobile.running);
  const pairing = (mobile?.pending.length ?? 0) > 0;
  const open = (e: React.MouseEvent) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const items: MenuItem[] = [
      { label: "Appearance…", icon: <Palette className="size-3.5" />, onClick: openAppearance },
      { label: "AI connections…", icon: <Plug className="size-3.5" />, onClick: () => openManageProviders() },
      { label: "AI memory…", icon: <Brain className="size-3.5" />, onClick: () => openMemory() },
      { label: "Terminals…", icon: <SquareTerminal className="size-3.5" />, onClick: openTerminalHost },
      { label: "Agent bots…", icon: <Bot className="size-3.5" />, onClick: openIntegrations },
      "separator",
      { label: "New window", icon: <AppWindow className="size-3.5" />, shortcut: NEW_WINDOW_SHORTCUT, onClick: () => void openNewWindow(useConnections.getState().focusProjectId) },
      { label: "Review page…", icon: <MousePointerClick className="size-3.5" />, onClick: openReviewDialog },
      { label: "Keyboard shortcuts…", icon: <Keyboard className="size-3.5" />, onClick: openShortcuts },
      { label: "Check for updates…", icon: <ArrowUpCircle className="size-3.5" />, onClick: () => void useUpdate.getState().check(true) },
      "separator",
      { label: "Export setup…", icon: <FileDown className="size-3.5" />, onClick: openSetupExport },
      { label: "Import setup…", icon: <FileUp className="size-3.5" />, onClick: openSetupImport },
      "separator",
      { label: "Set up DevCat…", icon: <Wand2 className="size-3.5" />, onClick: openSetup },
      { label: "Take the tour", icon: <Compass className="size-3.5" />, onClick: startTour },
    ];
    // anchored under the gear, right-aligned (the menu keeps itself inside the window)
    menu.show({ clientX: r.right, clientY: r.bottom + 2 }, items);
  };

  return (
    <>
      <button
        onClick={() => useMobile.getState().show()}
        title={pairing ? "Mobile pairing: a phone wants to pair" : phoneOn ? "Mobile pairing (phone access is on)" : "Mobile pairing"}
        aria-label="Mobile pairing"
        data-tour="mobile"
        className={clsx("relative flex h-6 items-center rounded px-1.5 hover:bg-hover", phoneOn ? "text-accent" : "text-muted hover:text-fg")}
      >
        <Smartphone className="size-3.5" />
        {pairing && <span className="absolute top-0.5 right-0.5 size-1.5 rounded-full bg-warn" />}
      </button>
      <UsageChip />
      <KeepAwakeButton keepAwake={keepAwake} />
      <button
        onClick={open}
        title="Settings"
        aria-label="Settings"
        data-tour="settings"
        className="flex h-6 items-center rounded px-1.5 text-muted hover:bg-hover hover:text-fg"
      >
        <Settings className="size-3.5" />
      </button>
      {menu.element}
    </>
  );
}
