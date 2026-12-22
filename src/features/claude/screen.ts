// What a tab's agent terminal shows now, for text DevCat types there without the user at it.
// Pure but for the map, so its rule is checked in node (review/link.check.ts).

const screens = new Map<string, () => string>();

/** The terminal of tab `tabId` tells what's on its screen; call the result when it goes. */
export function setScreen(tabId: string, read: () => string): () => void {
  screens.set(tabId, read);
  return () => { if (screens.get(tabId) === read) screens.delete(tabId); };
}

export const screenOf = (tabId: string): string => screens.get(tabId)?.() ?? "";

/** Does the program ask something a typed key or Enter would answer (a permission, a choice, trusting
 *  a folder)? Claude Code marks the chosen answer with ❯ and numbers them: "❯ 1. Yes". */
export function asksSomething(screen: string): boolean {
  return /^[\s│|]*[❯›>]\s*\d+[.)]\s/m.test(screen)
    || /\((?:y\/n|yes\/no)\)\s*[?:]?\s*$/im.test(screen)
    || /\b(?:enter|return) to (?:confirm|continue|submit|select)\b|\besc to (?:cancel|reject)\b/i.test(screen);
}
