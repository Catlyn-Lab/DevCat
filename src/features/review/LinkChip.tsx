// The Review toolbar's agent link: "Connect agent", or a chip naming the linked session with its menu.
import { ArrowRight, Bot, Check, ChevronDown } from "lucide-react";
import { Button } from "../../components/ui";
import { useTabs } from "../../store/tabs";
import { useContextMenu, type MenuItem } from "../connections/ContextMenu";
import { sessions } from "./session";
import type { ReviewLink } from "./useReviewLink";

export function LinkChip({ link, disabled, local }: { link: ReviewLink; disabled: boolean; local: boolean }) {
  const menu = useContextMenu();
  const { session: s } = link;
  const at = (e: React.MouseEvent<HTMLButtonElement>, items: MenuItem[]) => {
    const r = e.currentTarget.getBoundingClientRect();
    menu.show({ clientX: r.left, clientY: r.bottom + 2 }, items);
  };
  const others = (): MenuItem[] => {
    const open = sessions().filter((x) => x.tabId !== s?.tabId || x.id !== s.id);
    if (!open.length) return [{ label: s ? "No other session is open" : "No Claude Code or DevCat Agent session is open", disabled: true, onClick: () => {} }];
    return open.map((x) => ({ label: x.label, onClick: () => link.connect(x) }));
  };
  const go = () => s && useTabs.getState().activate(s.tabId);
  if (!s) {
    return (
      <>
        <Button size="sm" variant="ghost" disabled={disabled} title="Send your notes to an agent session, which can look at the page itself" onClick={(e) => at(e, others())}>
          <Bot className="size-3.5" /> {link.ended ? "Session ended" : "Connect agent"} <ChevronDown className="size-3" />
        </Button>
        {menu.element}
      </>
    );
  }
  const notes = (n: number) => `${n} unsent ${n === 1 ? "note" : "notes"}`;
  return (
    <div className="flex h-6 shrink-0 items-center rounded-md border border-line bg-raised text-xs">
      <button type="button" title={`Go to ${s.label} (${s.folder})`} onClick={go} className="flex h-full max-w-56 items-center gap-1 rounded-l-md px-2 hover:bg-hover">
        <ArrowRight className="size-3 shrink-0 text-accent" /><span className="truncate">{s.label}</span>
        {link.unsent > 0 && <span className="shrink-0 text-faint">· {link.unsent}</span>}
      </button>
      <button type="button" title="Agent session" aria-label="Agent session menu" className="flex h-full items-center rounded-r-md border-l border-line px-1 hover:bg-hover"
        onClick={(e) => at(e, [
          {
            icon: link.auto ? <Check className="size-3.5" /> : undefined,
            label: `Send notes as I add them${local || link.auto ? "" : " (off: this site could add notes itself)"}`,
            onClick: () => link.setAuto(!link.auto),
          },
          { label: `Send ${notes(link.unsent)}`, disabled: !link.unsent, onClick: link.sendNow },
          "separator",
          { label: "Go to session", onClick: go },
          { label: "Connect another session", submenu: others() },
          { label: "Disconnect", onClick: link.disconnect },
        ])}>
        <ChevronDown className="size-3" />
      </button>
      {menu.element}
    </div>
  );
}
