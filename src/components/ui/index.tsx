// Small set of shared UI primitives. Keep them dumb and composable.
import clsx from "clsx";
import { Loader2, X, type LucideIcon } from "lucide-react";
import { useEffect, useId, useRef, useState, type ButtonHTMLAttributes, type Ref, type PointerEvent as ReactPointerEvent, type InputHTMLAttributes, type ReactNode, type SelectHTMLAttributes, type TextareaHTMLAttributes } from "react";

type Variant = "primary" | "ghost" | "danger" | "default";

export function Button({ variant = "default", size = "md", className, loading, children, ...p }:
  ButtonHTMLAttributes<HTMLButtonElement> & { variant?: Variant; size?: "sm" | "md"; loading?: boolean; ref?: Ref<HTMLButtonElement> }) {
  return (
    <button
      {...p}
      disabled={p.disabled || loading}
      className={clsx(
        "inline-flex items-center gap-1.5 rounded-md font-medium transition-colors disabled:opacity-50 disabled:pointer-events-none whitespace-nowrap",
        size === "sm" ? "h-6 px-2 text-xs" : "h-7 px-3 text-[13px]",
        variant === "primary" && "bg-accent text-accent-fg hover:brightness-110",
        variant === "default" && "bg-raised border border-line hover:bg-hover",
        variant === "ghost" && "hover:bg-hover text-muted hover:text-fg",
        variant === "danger" && "bg-danger/15 text-danger border border-danger/30 hover:bg-danger/25",
        className,
      )}
    >
      {loading && <Spin icon={Loader2} className="size-3.5" />}
      {children}
    </button>
  );
}

export function IconButton({ title, className, children, active, ...p }:
  ButtonHTMLAttributes<HTMLButtonElement> & { title: string; active?: boolean }) {
  return (
    <button
      {...p}
      title={title}
      aria-label={title}
      className={clsx(
        "inline-flex items-center justify-center size-6 rounded text-muted hover:text-fg hover:bg-hover disabled:opacity-40 disabled:pointer-events-none",
        active && "text-accent bg-hover",
        className,
      )}
    >
      {children}
    </button>
  );
}

const field = "h-7 rounded-md bg-app border border-line px-2 text-[13px] text-fg placeholder:text-faint focus:border-accent focus:outline-none aria-invalid:border-danger";

/** Fields are full width unless the caller passes its own width (`w-*`, `flex-*`). */
const width = (className?: string) => (/(^|\s)!?(w-|flex-1|flex-auto|grow)/.test(className ?? "") ? undefined : "w-full");

export function Input({ className, ...p }: InputHTMLAttributes<HTMLInputElement>) {
  return <input spellCheck={false} autoCorrect="off" autoCapitalize="off" {...p} className={clsx(field, width(className), className)} />;
}

export function Textarea({ className, ...p }: TextareaHTMLAttributes<HTMLTextAreaElement>) {
  return <textarea spellCheck={false} {...p} className={clsx(field, width(className), "h-auto py-1.5 font-mono text-xs", className)} />;
}

export function Select({ className, children, ...p }: SelectHTMLAttributes<HTMLSelectElement>) {
  return <select {...p} className={clsx(field, width(className), "pr-6", className)}>{children}</select>;
}

export function Field({ label, children, hint, className }: { label: string; children: ReactNode; hint?: string; className?: string }) {
  return (
    <label className={clsx("flex flex-col gap-1", className)}>
      <span className="text-xs text-muted">{label}</span>
      {children}
      {hint && <span className="text-[11px] text-faint">{hint}</span>}
    </label>
  );
}

export function Checkbox({ label, checked, onChange }: { label: string; checked: boolean; onChange: (v: boolean) => void }) {
  return (
    <label className="inline-flex items-center gap-2 text-[13px] cursor-pointer">
      <input type="checkbox" className="accent-[var(--color-accent)]" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      {label}
    </label>
  );
}

export function Spinner({ className }: { className?: string }) {
  return <Spin icon={Loader2} className={clsx("size-4 text-muted", className)} />;
}

/** A spinning icon. Use this, never `animate-spin` on an icon: WebView2 can't hand a spinning <svg>
 *  to the GPU, so it redraws the window on every frame (about 10% of a core on a 160 Hz screen) for
 *  as long as the icon shows. The span spins instead, and the icon fills it, so `className` (size,
 *  color, margins, position) goes on the span. `spinning={false}` shows the icon still. */
export function Spin({ icon: Icon, spinning = true, className }: { icon: LucideIcon; spinning?: boolean; className?: string }) {
  return (
    <span className={clsx("flex", spinning && "animate-spin", className)}>
      <Icon className="size-full" />
    </span>
  );
}

export function Empty({ icon, title, children }: { icon?: ReactNode; title: string; children?: ReactNode }) {
  return (
    <div className="h-full w-full flex flex-col items-center justify-center gap-2 text-center p-6 text-muted">
      {icon && <div className="text-faint">{icon}</div>}
      <div className="text-fg/80 font-medium">{title}</div>
      {children && <div className="text-xs max-w-sm">{children}</div>}
    </div>
  );
}

export function ErrorBox({ error }: { error: string }) {
  return (
    <div className="selectable m-3 rounded-md border border-danger/30 bg-danger/10 p-3 font-mono text-xs text-danger whitespace-pre-wrap">
      {error}
    </div>
  );
}

/** Open dialogs, innermost last — only the topmost one reacts to Escape. */
const dialogStack: { saved: (value?: unknown) => void; overlay: HTMLElement }[] = [];
/** Whether a dialog is open: it takes Esc, whatever has the focus behind it. */
export const dialogOpen = () => dialogStack.length > 0;

// While a dialog shows, everything else in the window is inert: no clicks, no focus, hidden from screen
// readers. Menus and popups that appear later stay usable, and so do toasts.

/** The innermost dialog on screen (one in a hidden tab doesn't count). */
const shownDialog = () => [...dialogStack].reverse().find(({ overlay }) => overlay.getClientRects().length > 0 && getComputedStyle(overlay).visibility !== "hidden")?.overlay ?? null;

let inertFor: HTMLElement | null = null;
let inerted: HTMLElement[] = [];
/** A tab switched can hide a dialog or show one again: the hosts' `inert` says when (Workspace.tsx). */
let tabWatch: MutationObserver | null = null;

function updateInert(changed = false) {
  const top = shownDialog();
  if (top !== inertFor || changed) {
    for (const el of inerted) el.inert = false;
    inerted = [];
    inertFor = top;
    for (let el = top; el && el !== document.body; el = el.parentElement) {
      for (const s of el.parentElement!.children) {
        // (tab hosts are Workspace's to set)
        if (s === el || !(s instanceof HTMLElement) || s.inert || s.matches('[data-tab-host], section[aria-label^="Notifications"]')) continue;
        s.inert = true;
        inerted.push(s);
      }
    }
  }
  // drop the records of what was just set here
  tabWatch?.takeRecords();
}

function watchTabs() {
  if (!dialogStack.length) {
    tabWatch?.disconnect();
    tabWatch = null;
  } else if (!tabWatch) {
    tabWatch = new MutationObserver(() => updateInert());
    tabWatch.observe(document.body, { subtree: true, attributes: true, attributeFilter: ["inert"] });
  }
}

/** Tab and Shift+Tab go round inside the dialog. (Bubble phase: an editor that uses Tab keeps it.) */
function trapTab(e: KeyboardEvent) {
  if (e.key !== "Tab" || e.defaultPrevented || e.ctrlKey || e.altKey || e.metaKey) return;
  const panel = shownDialog()?.firstElementChild as HTMLElement | null | undefined;
  if (!panel) return;
  const at = document.activeElement;
  // in a menu or popup outside the dialog: leave it to that
  if (at && at !== document.body && !panel.contains(at)) return;
  const stops = [...panel.querySelectorAll<HTMLElement>('a[href], button, input, select, textarea, [tabindex], [contenteditable="true"]')]
    .filter((el) => el.tabIndex >= 0 && !el.matches(":disabled") && el.getClientRects().length > 0);
  const [first, last] = [stops[0], stops[stops.length - 1]];
  const outside = !at || at === document.body || at === panel;
  if (!outside && at !== (e.shiftKey ? first : last)) return;
  e.preventDefault();
  ((e.shiftKey ? last : first) ?? panel).focus();
}

/** Call after a save (or a discard) that keeps the dialog open: what was typed isn't at risk any more.
 *  With `value` (what was saved), only the fields that hold it are forgotten. */
export function dialogSaved(value?: unknown) {
  dialogStack[dialogStack.length - 1]?.saved(value);
}

/** Esc and a click outside ask before they close a dialog that would lose something: a field the user
 *  typed in, or what `dirty` says, for dialogs that know better. */
export function Dialog({ open, onClose, title, children, footer, width = 560, dirty }:
  { open: boolean; onClose: () => void; title: ReactNode; children: ReactNode; footer?: ReactNode; width?: number; dirty?: boolean }) {
  // the fields typed in; also one that left the page: a form with tabs keeps its value
  const typed = useRef(new Set<Element>());
  const [asking, setAsking] = useState(false);
  useEffect(() => { if (!open) { typed.current.clear(); setAsking(false); } }, [open]);
  const dismiss = () => {
    if (dirty ?? typed.current.size > 0) setAsking(true);
    else onClose();
  };
  const dismissRef = useRef(dismiss);
  dismissRef.current = dismiss;
  const overlay = useRef<HTMLDivElement>(null);
  const titleId = useId();
  // what had the focus before it opened (read while rendering: an autoFocus inside takes it right after)
  const opener = useRef<HTMLElement | null>(null);
  if (!open) opener.current = null;
  else opener.current ??= document.activeElement as HTMLElement | null;
  // A dialog opened from another one (e.g. "Delete?" from a settings dialog) goes on top of it.
  const [depth, setDepth] = useState(0);
  useEffect(() => {
    if (!open) return;
    const el = overlay.current!;
    const me = {
      overlay: el,
      saved: (value?: unknown) => {
        if (value === undefined) return typed.current.clear();
        const saved = JSON.stringify(value);
        for (const el of typed.current) {
          if (saved.includes(JSON.stringify((el as HTMLInputElement).value.trim()))) typed.current.delete(el);
        }
      },
    };
    dialogStack.push(me);
    setDepth(dialogStack.length);
    const h = (e: KeyboardEvent) => {
      if (e.key === "Escape" && dialogStack[dialogStack.length - 1] === me) dismissRef.current();
    };
    window.addEventListener("keydown", h);
    if (dialogStack.length === 1) window.addEventListener("keydown", trapTab);
    updateInert(true);
    watchTabs();
    if (shownDialog() === el && !el.contains(document.activeElement)) (el.firstElementChild as HTMLElement).focus({ preventScroll: true });
    return () => {
      window.removeEventListener("keydown", h);
      dialogStack.splice(dialogStack.indexOf(me), 1);
      if (!dialogStack.length) window.removeEventListener("keydown", trapTab);
      updateInert(true);
      watchTabs();
      // back to where the user was, unless something else took the focus meanwhile
      if (!document.activeElement || document.activeElement === document.body) opener.current?.focus({ preventScroll: true });
    };
    // only `open`: pushing again on each new `onClose` would put this dialog above the ones it opened
  }, [open]);
  // Dragged by its title bar; it opens centred again each time.
  const [offset, setOffset] = useState({ x: 0, y: 0 });
  useEffect(() => { if (open) setOffset({ x: 0, y: 0 }); }, [open]);
  const startDrag = (e: ReactPointerEvent<HTMLDivElement>) => {
    if (e.button !== 0 || (e.target as HTMLElement).closest("button, a, input, select, textarea")) return;
    e.preventDefault();
    const box = (e.currentTarget.parentElement as HTMLElement).getBoundingClientRect();
    const start = { x: e.clientX, y: e.clientY, ox: offset.x, oy: offset.y };
    // Keep at least part of the title bar on screen so it can always be dragged back.
    const keep = 80;
    const minX = start.ox + keep - box.right, maxX = start.ox + window.innerWidth - keep - box.left;
    const minY = start.oy - box.top, maxY = start.oy + window.innerHeight - 40 - box.top;
    const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
    const move = (ev: PointerEvent) => setOffset({
      x: clamp(start.ox + ev.clientX - start.x, minX, maxX),
      y: clamp(start.oy + ev.clientY - start.y, minY, maxY),
    });
    const up = () => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", up);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", up);
  };
  if (!open) return null;
  return (
    <>
    {/* preventDefault: the click must not take the focus from the question it opens */}
    <div ref={overlay} className="fixed inset-0 z-50 flex items-center justify-center bg-black/50" style={{ zIndex: 50 + depth }} onMouseDown={(e) => { e.preventDefault(); dismiss(); }}>
      <div
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        className="flex max-h-[88vh] flex-col rounded-lg border border-line bg-panel shadow-2xl outline-none"
        style={{ width, transform: offset.x || offset.y ? `translate(${offset.x}px, ${offset.y}px)` : undefined }}
        onMouseDown={(e) => e.stopPropagation()}
        onInput={(e) => {
          // text only: switches and pickers often apply at once
          const t = e.target;
          if (t instanceof Element && !t.hasAttribute("data-filter")
            && (t instanceof HTMLTextAreaElement || (t instanceof HTMLInputElement && !["checkbox", "radio", "range", "color", "search"].includes(t.type)))) typed.current.add(t);
        }}
      >
        <div className="flex h-10 cursor-move select-none items-center justify-between border-b border-line px-4" onPointerDown={startDrag}>
          <div id={titleId} className="font-semibold">{title}</div>
          <IconButton title="Close" onClick={onClose}><X className="size-4" /></IconButton>
        </div>
        <div className="min-h-0 flex-1 overflow-auto p-4">{children}</div>
        {footer && <div className="flex items-center justify-end gap-2 border-t border-line px-4 py-2.5">{footer}</div>}
      </div>
    </div>
    {asking && (
      <Dialog open dirty={false} title="Discard changes?" width={380} onClose={() => setAsking(false)}
        footer={<>
          <Button autoFocus onClick={() => setAsking(false)}>Keep editing</Button>
          <Button variant="danger" onClick={() => { setAsking(false); onClose(); }}>Discard</Button>
        </>}>
        <div className="text-[13px] text-fg/90">What you typed here will be lost.</div>
      </Dialog>
    )}
    </>
  );
}

/** Thin horizontal toolbar used at the top of tabs. */
export function Toolbar({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={clsx("flex h-9 shrink-0 items-center gap-1 border-b border-line bg-panel px-2", className)}>{children}</div>;
}

export function Badge({ children, tone = "default" }: { children: ReactNode; tone?: "default" | "ok" | "warn" | "danger" | "info" | "accent" }) {
  return (
    <span className={clsx(
      "inline-flex items-center rounded px-1.5 py-px text-[11px] font-medium",
      tone === "default" && "bg-hover text-muted",
      tone === "ok" && "bg-ok/15 text-ok",
      tone === "warn" && "bg-warn/15 text-warn",
      tone === "danger" && "bg-danger/15 text-danger",
      tone === "info" && "bg-info/15 text-info",
      tone === "accent" && "bg-accent/15 text-accent",
    )}>{children}</span>
  );
}
