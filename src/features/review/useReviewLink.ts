// The link between a Review tab and an agent session: connecting, and sending the notes the session
// hasn't got yet (see link.ts for what and session.ts for how).
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { api, errMsg } from "../../lib/api";
import type { ReviewDoc } from "../../lib/types";
import { isTabVisible } from "../../store/tabs";
import { changes, markSent, MAX_AT_ONCE, message, onThisComputer, type Sent } from "./link";
import { deliver, sessions, useSessionAlive, type Session } from "./session";

/** After the last change to the notes: a note and its image, or two quick ones, go together. */
const SETTLE_MS = 1200;
/** A session that couldn't take it is asked again this often. */
const RETRY_MS = 1500;

export interface ReviewLink {
  session: Session | null;
  /** The linked session went away; the review goes on without it. */
  ended: boolean;
  /** "Send notes as I add them". */
  auto: boolean;
  /** How many notes, edits and removals the session hasn't got. */
  unsent: number;
  /** Does the session have this note as it is now? */
  has: (uid: number) => boolean;
  connect: (s: Session, quiet?: boolean) => void;
  disconnect: () => void;
  setAuto: (on: boolean) => void;
  sendNow: () => void;
}

export function useReviewLink({ tabId, id, doc, first, quiet, say }: {
  tabId: string;
  id: string | null;
  doc: ReviewDoc | null;
  /** The tab of the session the review was opened from. */
  first?: string;
  /** That session knows about the review already (its agent opened it). */
  quiet?: boolean;
  say: (status: string | null) => void;
}): ReviewLink {
  const [session, setSession] = useState<Session | null>(null);
  const [ended, setEnded] = useState(false);
  const [auto, setAutoOn] = useState(true);
  const [sent, setSent] = useState<Sent>({});
  const alive = useSessionAlive(session);
  const pending = useMemo(() => (session && doc ? changes(doc.notes, sent) : []), [session, doc, sent]);

  // what the sender reads when it runs
  const now = useRef({ session, doc, sent, auto, pending });
  now.current = { session, doc, sent, auto, pending };
  const intro = useRef<string | null>(null);
  const forced = useRef(false); // the user clicked Send
  const busy = useRef(false);
  const timer = useRef(0);

  const pump = useCallback(async () => {
    timer.current = 0;
    const { session: s, doc: d, pending: list, auto: on } = now.current;
    if (busy.current || !s || !d || !id) return;
    let notes = forced.current || on ? list : [];
    // the page can add notes too: without the user looking, or many at once, nothing goes by itself
    if (!forced.current && notes.length) {
      if (notes.length > MAX_AT_ONCE) {
        setAutoOn(false);
        say(`${notes.length} notes at once: check them, then send them from the agent menu`);
        notes = [];
      } else if (!isTabVisible(tabId) || document.visibilityState !== "visible") {
        timer.current = window.setTimeout(() => void pump(), RETRY_MS);
        notes = [];
      }
    }
    if (!notes.length && !intro.current) return;
    busy.current = true;
    let again = false;
    try {
      const uids = notes.filter((c) => c.kind !== "removed").map((c) => c.uid);
      const lines = uids.length ? Object.fromEntries((await api.reviewLines(id, uids)).map((l) => [l.uid, l.line])) : {};
      const text = [intro.current, message(id, notes, lines)].filter(Boolean).join("\n\n");
      const how = text ? await deliver(s, text) : "sent";
      if (now.current.session !== s) return; // connected elsewhere meanwhile
      if (how === "sent") {
        intro.current = null;
        forced.current = false;
        setSent((x) => markSent(x, d.notes, notes));
        say(notes.length ? `Sent ${notes.length === 1 ? "1 note" : `${notes.length} notes`} to ${s.label}` : `Connected to ${s.label}`);
      } else if (how !== "gone") {
        again = true;
        say(how === "asking" ? "Claude Code asks something: answer it there, then the notes go to it"
          : how === "draft" ? "Claude Code's prompt isn't empty: send or clear your text there, then the notes go to it"
          : "Claude Code is working: the notes go to it when its turn ends");
      }
    } catch (e) {
      forced.current = false;
      say(errMsg(e));
    } finally {
      busy.current = false;
      if (again && !timer.current) timer.current = window.setTimeout(() => void pump(), RETRY_MS);
    }
  }, [id, tabId, say]);

  const soon = useCallback((ms: number) => {
    if (timer.current) clearTimeout(timer.current);
    timer.current = window.setTimeout(() => void pump(), ms);
  }, [pump]);
  useEffect(() => () => { if (timer.current) clearTimeout(timer.current); }, []);

  useEffect(() => { if (session && pending.length && auto) soon(SETTLE_MS); }, [session, pending, auto, soon]);

  const connect = useCallback((s: Session, isQuiet = false) => {
    if (!id || !doc) return;
    const on = onThisComputer(doc.target);
    api.reviewLink(id, { kind: s.kind, id: s.id, folder: s.folder }, on).then((text) => {
      intro.current = isQuiet ? null : text;
      forced.current = false;
      setSent({});
      setAutoOn(on);
      setEnded(false);
      setSession(s);
      now.current = { ...now.current, session: s, sent: {} };
      if (isQuiet) say(`Connected to ${s.label}`);
      else soon(0);
    }, (e) => say(errMsg(e)));
  }, [id, doc, say, soon]);

  const drop = useCallback(() => {
    intro.current = null;
    forced.current = false;
    if (timer.current) { clearTimeout(timer.current); timer.current = 0; }
    if (id) void api.reviewLink(id, null, false).catch(() => {});
  }, [id]);
  const disconnect = useCallback(() => { drop(); setSession(null); setSent({}); setEnded(false); say(null); }, [drop, say]);

  // the session's tab closed, or its agent ended
  useEffect(() => {
    if (!session || alive) return;
    drop();
    setSession(null);
    setEnded(true);
    say(`${session.label} ended: the notes stay here`); // not "answer it there" any more
  }, [session, alive, drop, say]);

  // opened from a session: connect once the review is there
  const opened = useRef(false);
  useEffect(() => {
    if (!id || !doc || opened.current) return;
    opened.current = true;
    const s = first ? sessions().find((x) => x.tabId === first) : undefined;
    if (s) connect(s, quiet);
  }, [id, doc, first, quiet, connect]);

  return {
    session, ended, auto, unsent: pending.length,
    has: (uid) => !!sent[uid] && !pending.some((c) => c.uid === uid),
    connect, disconnect,
    setAuto: setAutoOn,
    sendNow: () => { forced.current = true; soon(0); },
  };
}
