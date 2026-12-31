// A chat that stays at its newest message until the user scrolls up (window and phone). A picture
// that loads makes it longer without a new message, so its height is watched too; and only going up
// counts as leaving: a longer chat isn't.
import { useEffect, useLayoutEffect, useRef, useState, type UIEvent } from "react";

export function useFollow(deps: unknown[]) {
  const scroller = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  const stick = useRef(true);
  const top = useRef(0);
  const [up, setUp] = useState(false);
  const down = () => { const el = scroller.current; if (el && stick.current) { el.scrollTop = el.scrollHeight; top.current = el.scrollTop; } };
  // eslint-disable-next-line react-hooks/exhaustive-deps
  useLayoutEffect(down, deps);
  const shown = !!scroller.current;
  useEffect(() => {
    const o = new ResizeObserver(down);
    [scroller.current, inner.current].forEach((e) => e && o.observe(e));
    return () => o.disconnect();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [shown, ...deps.slice(0, 1)]);
  return {
    scroller, inner, up,
    toEnd: () => { stick.current = true; setUp(false); down(); },
    /** Stay where the user is (earlier messages come in above). */
    hold: () => { stick.current = false; },
    onScroll: (e: UIEvent<HTMLDivElement>) => {
      const el = e.currentTarget;
      if (el.scrollHeight - el.scrollTop - el.clientHeight < 50) stick.current = true;
      else if (el.scrollTop < top.current - 2) stick.current = false;
      top.current = el.scrollTop;
      setUp(!stick.current);
    },
  };
}
