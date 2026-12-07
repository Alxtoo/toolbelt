// Convert history recording (CV-4), shared by the Convert page and the flyout search. The Rust call is passed in, so
// the rules are testable (scripts/convert.test.mjs).
import type { Conversion } from './convert';

export interface Entry { id: number; expr: string; result: string; copy: string; at: number; uses: number }
type Save = (a: { expr: string; result: string; copy: string; replace: number | null }) => Promise<{ id: number; created: boolean }>;

const lower = (s: string) => s.trim().toLowerCase().replace(/\s+/g, ' ');

/** Still typing the same conversion: one is a prefix of the other. "10 km to m" -> "10 km to mi" yes, "10 kg to lb" no. */
export function sameDraft(a: string, b: string): boolean {
  const [x, y] = [lower(a), lower(b)];
  return x !== '' && y !== '' && (x.startsWith(y) || y.startsWith(x));
}

/**
 * `draft`: the last record of the conversion being edited. While `created` (an auto-record made that row), a later
 * record of the same draft replaces it ("10 km to m" then "10 km to mi" keeps only the last). A copy keeps the entry for
 * good, with exactly the result shown and copied (M9: `now in tokyo` auto-recorded at 10:00, copied at 10:01, keeps 10:01).
 * The same expression is never auto-recorded twice in a row ("now in tokyo" ticks).
 */
export function recorder(save: Save) {
  let draft: { id: number; created: boolean; expr: string; result: string; copy: string } | null = null;
  return {
    /** Records `expr` = `r`: `auto` when it stayed on screen 2 s, else a copy. True when a row was written. */
    async record(expr: string, r: Conversion, auto: boolean): Promise<boolean> {
      let replace: number | null = null;
      if (draft?.expr === expr) {
        if (auto) return false;
        if (draft.created) {
          // A copy of the row its auto-record just made: the same run, kept for good (before any await, so a pending
          // auto-record can't replace it). A since-changed result rewrites that row (Rust: no second use counted).
          draft = { ...draft, created: false };
          if (draft.result === r.display && draft.copy === r.copy) return false;
          replace = draft.id;
        }
      } else if (draft?.created && sameDraft(draft.expr, expr)) replace = draft.id;
      const rec = await save({ expr, result: r.display, copy: r.copy, replace });
      draft = { id: rec.id, created: auto && rec.created, expr, result: r.display, copy: r.copy };
      return true;
    },
    /** An entry was loaded into the input: looking at it isn't a new run. */
    load(h: { id: number; expr: string; result: string; copy: string }) {
      draft = { id: h.id, created: false, expr: h.expr, result: h.result, copy: h.copy };
    },
    /** Entry `id` is kept for good (copied from the list), so a pending auto-record can't replace it. */
    keep(id: number) {
      if (draft?.id === id) draft = { ...draft, created: false };
    },
    /** Entry `id` was deleted; no id: the input was emptied or the history cleared. */
    forget(id?: number) {
      if (id === undefined || draft?.id === id) draft = null;
    },
  };
}
