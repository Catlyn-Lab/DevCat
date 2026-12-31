// Title bar: the phone (pairing) and keep-awake icons, then one Settings menu (appearance, AI memory,
// new window, review page, updates). The phone shows when it's on or a phone wants to pair; the cup, how long
// the computer is kept awake.
// Tickets have their own view in the left bar.
import clsx from "clsx";
import { useEffect } from "react";
import { toast } from "sonner";
import { AppWindow, ArrowUpCircle, Bot, Brain, Compass, FileDown, FileUp, ImageUp, Keyboard, MousePointerClick, Palette, Pause, Play, Plug, Settings, Smartphone, SquareTerminal, Wand2 } from "lucide-react";
import { openSetup, startTour } from "../../features/onboarding/store";
import { openAlwaysUpload } from "../../features/github/AlwaysUploadDialog";
import { openIntegrations } from "../../features/integrations/store";
import { openAppearance } from "../../features/appearance/AppearanceDialog";
import { useContextMenu, type MenuItem } from "../../features/connections/ContextMenu";
import { setMcpPaused, useMcpPaused, watchMcpPaused } from "../../features/connections/mcp/paused";
import { openManageProviders } from "../../features/claude/providers";
import { UsageChip } from "../../features/claude/usage";
import { KeepAwakeButton, useKeepAwake } from "../../features/keepawake/KeepAwakeButton";
import { openMemory } from "../../features/memory/MemoryDialog";
import { useMobile } from "../../features/mobile/store";
import { openReviewDialog } from "../../features/review/ReviewUrlDialog";
import { openTerminalHost } from "../../features/terminal/TerminalHostDialog";
import { openSetupExport, openSetupImport } from "../../features/setupTransfer/SetupTransferDialog";
import { useUpdate } from "../../features/update/store";
import { errMsg } from "../../lib/api";
import { NEW_WINDOW_SHORTCUT, openNewWindow } from "../../lib/windows";
import { useConnections } from "../../store/connections";
import { openShortcuts } from "./ShortcutsDialog";

export function SettingsMenu() {
  const menu = useContextMenu();
  const keepAwake = useKeepAwake();
  const mobile = useMobile((s) => s.status);
  const phoneOn = !!(mobile?.settings.enabled && mobile.running);
  const paused = useMcpPaused((s) => s.paused);
  useEffect(watchMcpPaused, []);
  const pause = async (on: boolean) => {
    try {
      await setMcpPaused(on);
      if (on) toast.info("AI access is paused", { description: "Agents over MCP can't use DevCat's tools until you resume it." });
      else toast.success("AI access is on again");
    } catch (e) {
      toast.error(errMsg(e));
    }
  };
  const pairing = (mobile?.pending.length ?? 0) > 0;
  const open = (e: React.MouseEvent) => {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const items: MenuItem[] = [
      { label: "Appearance…", icon: <Palette className="size-3.5" />, onClick: openAppearance },
      { label: "AI connections…", icon: <Plug className="size-3.5" />, onClick: () => openManageProviders() },
      { label: "AI memory…", icon: <Brain className="size-3.5" />, onClick: () => openMemory() },
      { label: "Terminals…", icon: <SquareTerminal className="size-3.5" />, onClick: openTerminalHost },
      { label: "Chat apps (Telegram, Discord)…", icon: <Bot className="size-3.5" />, onClick: openIntegrations },
      { label: "GitHub images…", icon: <ImageUp className="size-3.5" />, onClick: openAlwaysUpload },
      paused
        ? { label: "Resume AI access", icon: <Play className="size-3.5" />, onClick: () => void pause(false) }
        : { label: "Pause AI access", icon: <Pause className="size-3.5" />, onClick: () => void pause(true) },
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
        title={paused ? "Settings (AI access is paused)" : "Settings"}
        aria-label="Settings"
        data-tour="settings"
        className="relative flex h-6 items-center rounded px-1.5 text-muted hover:bg-hover hover:text-fg"
      >
        <Settings className="size-3.5" />
        {paused && <span className="absolute top-0.5 right-0.5 size-1.5 rounded-full bg-warn" />}
      </button>
      {menu.element}
    </>
  );
}
