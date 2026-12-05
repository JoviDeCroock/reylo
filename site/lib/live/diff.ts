// What changed between the types a reader saw and the types an edit gave them, so the types pane (lib/live/app.tsx) can flash it: the words that are new, or where words were only taken out (a `| null` gone), the word before them. Words are matched across the whole text by their longest common subsequence, never line by line, since a type that grows past the pane's width is broken over new lines with nothing else changed.

/** For a line of the new text, by its index, the character ranges that are new in it. */
export type Marks = Map<number, [number, number][]>;

/** The pairs of indexes, in order, of a longest common subsequence of `a` and `b`. */
function common(a: string[], b: string[]): [number, number][] {
  const n = a.length;
  const m = b.length;
  const table = Array.from({ length: n + 1 }, () => new Uint16Array(m + 1));
  for (let i = n - 1; i >= 0; i--) for (let j = m - 1; j >= 0; j--) table[i]![j] = a[i] === b[j] ? table[i + 1]![j + 1]! + 1 : Math.max(table[i + 1]![j]!, table[i]![j + 1]!);
  const pairs: [number, number][] = [];
  for (let i = 0, j = 0; i < n && j < m; ) {
    if (a[i] === b[j]) pairs.push([i++, j++]);
    else if (table[i + 1]![j]! >= table[i]![j + 1]!) i++;
    else j++;
  }
  return pairs;
}

const WORD = /[A-Za-z_$][\w$]*|\d+(?:\.\d+)?|"(?:[^"\\]|\\.)*"|'(?:[^'\\]|\\.)*'|\S/g;

type Word = { text: string; line: number; start: number; end: number };

function words(text: string): Word[] {
  return text.split('\n').flatMap((line, n) => [...line.matchAll(WORD)].map((m) => ({ text: m[0], line: n, start: m.index!, end: m.index! + m[0].length })));
}

/** What is new in `next` against `prev`, by line. */
export function changes(prev: string, next: string): Marks {
  const a = words(prev);
  const b = words(next);
  const lines = next.split('\n');
  // The words both start and end with are matched first, so an edit's comparison is only the few words around it.
  let head = 0;
  while (head < a.length && head < b.length && a[head]!.text === b[head]!.text) head++;
  let tail = 0;
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail]!.text === b[b.length - 1 - tail]!.text) tail++;
  const midA = a.slice(head, a.length - tail).map((w) => w.text);
  const midB = b.slice(head, b.length - tail).map((w) => w.text);
  // Past a bound, whatever changed in the middle flashes whole rather than holding up the page.
  const middle = midA.length * midB.length > 250_000 ? [] : common(midA, midB);
  const pairs: [number, number][] = [
    ...Array.from({ length: head }, (_, k) => [k, k] as [number, number]),
    ...middle.map(([i, j]) => [i + head, j + head] as [number, number]),
    ...Array.from({ length: tail }, (_, k) => [a.length - tail + k, b.length - tail + k] as [number, number]),
  ];
  const marked = new Set<number>();
  // Between two matched words (and before the first, after the last): what `next` added there, or, where it only took words out, the word before the gap.
  let i = 0;
  let j = 0;
  for (const [pi, pj] of [...pairs, [a.length, b.length] as [number, number]]) {
    for (let k = j; k < pj; k++) marked.add(k);
    if (pj === j && pi > i) {
      const at = j > 0 ? j - 1 : pj;
      if (at < b.length) marked.add(at);
    }
    i = pi + 1;
    j = pj + 1;
  }
  const marks: Marks = new Map();
  for (const k of [...marked].sort((x, y) => x - y)) {
    const w = b[k]!;
    const ranges = marks.get(w.line) ?? [];
    const last = ranges.at(-1);
    // Words new together, with only space between them on their line, flash as one.
    if (last && marked.has(k - 1) && b[k - 1]!.line === w.line && /^\s*$/.test(lines[w.line]!.slice(last[1], w.start))) last[1] = w.end;
    else ranges.push([w.start, w.end]);
    marks.set(w.line, ranges);
  }
  return marks;
}
