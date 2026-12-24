// Pieces of the AI workspace sidebar that Computers shows for another computer's folder too.
import clsx from "clsx";
import { ChevronDown, ChevronRight } from "lucide-react";
import { useEffect, useRef, type MouseEvent, type ReactNode } from "react";

/** Runs `fn` every `ms` while the window is visible (and once when it becomes visible again).
 *  `ms` 0: off. */
export function useVisibleInterval(fn: () => void, ms: number) {
  const ref = useRef(fn);
  ref.current = fn;
  useEffect(() => {
    if (!ms) return;
    const t = setInterval(() => { if (!document.hidden) ref.current(); }, ms);
    const vis = () => { if (!document.hidden) ref.current(); };
    document.addEventListener("visibilitychange", vis);
    return () => { clearInterval(t); document.removeEventListener("visibilitychange", vis); };
  }, [ms]);
}

/** Where a menu under a button goes. */
export const under = (e: MouseEvent) => {
  const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
  return { clientX: r.left, clientY: r.bottom + 2 };
};

/** The folder the sidebar works in: its name, where it is, and a menu to switch. */
export function FolderButton({ icon, name, path, title, onClick, children }: {
  icon: ReactNode; name: string | null; path?: string | null; title: string; onClick: (e: MouseEvent) => void; children?: ReactNode;
}) {
  return (
    <button className="flex w-full items-center gap-1.5 rounded px-1.5 py-1 text-left hover:bg-hover" title={title} onClick={onClick}>
      {icon}
      <div className="min-w-0 flex-1">
        <div className={clsx("truncate text-[13px] font-medium", !name && "text-muted")}>{name ?? "Open folder…"}</div>
        {path && <div className="truncate text-[11px] text-faint">{path}</div>}
      </div>
      {children}
      <ChevronDown className="size-3.5 shrink-0 text-faint" />
    </button>
  );
}

export function SectionHeader({ title, open, onToggle, count, children }: {
  title: string; open: boolean; onToggle: () => void; count?: number; children?: ReactNode;
}) {
  return (
    <div className="group flex h-7 shrink-0 items-center gap-1 pr-1.5 pl-1">
      <button className="flex min-w-0 flex-1 items-center gap-1 text-[11px] font-semibold tracking-wider text-muted uppercase hover:text-fg" onClick={onToggle}>
        <ChevronRight className={clsx("size-3 transition-transform duration-100", open && "rotate-90")} />
        <span className="truncate">{title}</span>
        {count != null && <span className="font-normal text-faint normal-case">{count}</span>}
      </button>
      {children}
    </div>
  );
}
