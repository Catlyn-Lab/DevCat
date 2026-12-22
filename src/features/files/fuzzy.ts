// Fuzzy search in paths, for Go to File and the agent chat's @ list.
const isBoundary = (s: string, i: number) => i === 0 || "/\\._- ".includes(s[i - 1]) || (s[i] >= "A" && s[i] <= "Z" && s[i - 1] >= "a" && s[i - 1] <= "z");

/** Fuzzy match of `q` (lowercase, no spaces) in `path`: letters in order, matched from the end so
 *  they land in the file name when they can. Higher score = better; null = no match. */
export function fuzzy(q: string, path: string): { score: number; hits: number[] } | null {
  const lower = path.toLowerCase();
  const hits: number[] = [];
  let j = lower.length - 1;
  for (let i = q.length - 1; i >= 0; i--) {
    while (j >= 0 && lower[j] !== q[i]) j--;
    if (j < 0) return null;
    hits.push(j--);
  }
  hits.reverse();
  const nameStart = path.lastIndexOf("/") + 1;
  const name = lower.slice(nameStart);
  // the extension counts little: `.tsx` shouldn't make `t` look like the start of a word
  const dot = lower.lastIndexOf(".");
  const ext = dot > nameStart ? dot : lower.length;
  let score = 0;
  hits.forEach((h, k) => {
    score += 1;
    if (k > 0 && h === hits[k - 1] + 1) score += 5;
    if (h > ext) return;
    if (isBoundary(path, h)) score += 6;
    if (h === nameStart) score += 8;
    if (h >= nameStart) score += 6;
  });
  if (name.startsWith(q)) score += 25;
  else if (name.includes(q)) score += 15;
  else if (lower.includes(q)) score += 8;
  return { score: score - path.length * 0.02 - (hits[hits.length - 1] - hits[0]) * 0.05, hits };
}
