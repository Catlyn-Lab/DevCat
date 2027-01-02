// Writing an `@` in a topic's message box: which names to offer, and putting the chosen one in the text. The
// computer and the phone draw the list themselves.
import { useMemo, useState, type KeyboardEvent, type RefObject, type SyntheticEvent } from "react";
import { mentionBeing, namesFor, withMention } from "./logic";

export function useMentions(text: string, setText: (t: string) => void, box: RefObject<HTMLTextAreaElement | null>, people: { name: string; admin: boolean }[] | null) {
  const [caret, setCaret] = useState(0);
  const [pick, setPick] = useState(0);
  // (put away with Esc, until something else is typed)
  const [hidden, setHidden] = useState("");
  const at = useMemo(() => (people && hidden !== text ? mentionBeing(text, caret) : null), [people, hidden, text, caret]);
  const found = useMemo(() => (at && people ? namesFor(at.query, people) : []), [at, people]);
  // (written in full, and nothing else fits: there's nothing to choose)
  const names = found.length === 1 && found[0].toLowerCase() === at?.query.toLowerCase() ? [] : found;
  const row = Math.min(pick, names.length - 1);
  const put = (start: number, end: number, name: string) => {
    const r = withMention(text, start, end, name);
    setText(r.text);
    setCaret(r.caret);
    setPick(0);
    requestAnimationFrame(() => { box.current?.focus(); box.current?.setSelectionRange(r.caret, r.caret); });
  };
  const choose = (name: string) => { if (at) put(at.start, caret, name); };
  return {
    names, row, choose,
    /** Mention one more, where the text ends. */
    add: (name: string) => put(text.length, text.length, name),
    /** The cursor moved (`onSelect`). */
    onSelect: (e: SyntheticEvent<HTMLTextAreaElement>) => { const n = e.currentTarget.selectionStart; if (n !== caret) { setCaret(n); setPick(0); } },
    /** True: the key was for the list. */
    onKey: (e: KeyboardEvent): boolean => {
      if (!names.length || e.nativeEvent.isComposing) return false;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") setPick((row + (e.key === "ArrowDown" ? 1 : names.length - 1)) % names.length);
      else if ((e.key === "Enter" && !e.shiftKey && !e.metaKey && !e.ctrlKey) || e.key === "Tab") choose(names[row]);
      else if (e.key === "Escape") setHidden(text);
      else return false;
      e.preventDefault();
      e.stopPropagation();
      return true;
    },
  };
}
