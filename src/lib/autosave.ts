// Settings autosave helpers (pure; tested by scripts/autosave.test.mjs). Saving itself: lib/settings.ts.

/** Runs async jobs one at a time, in call order; a failed job doesn't stop the next. */
export function serial() {
  let last: Promise<unknown> = Promise.resolve();
  return <T>(job: () => Promise<T>): Promise<T> => {
    const p = last.then(job, job);
    last = p.catch(() => {});
    return p;
  };
}

/** Checked before a value goes to Rust (which checks hotkeys for real, by registering them). Null: fine. */
export function invalid(field: string, value: unknown): string | null {
  if (field === 'history_limit') {
    const n = typeof value === 'number' ? value : NaN;
    return Number.isInteger(n) && n >= 1 && n <= 100_000 ? null : 'Enter a whole number from 1 to 100000';
  }
  return null;
}

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);

/**
 * Merges the saved settings (`saved`, from a save or the settings-changed event) into the form (`form`) and its field
 * errors. A field being typed or saved (`busy`) keeps what's on screen. A refused value stays on screen with its error
 * until it's edited; every other field takes the saved value. Hotkey errors from Rust show on fields that show the
 * saved value.
 */
export function merge<T extends Record<string, unknown>>(
  form: T,
  errs: Record<string, string>,
  saved: T & { hotkey_errors?: Record<string, string> },
  busy: (field: string) => boolean,
): { form: T; errs: Record<string, string> } {
  const out = { ...form } as Record<string, unknown>;
  const next: Record<string, string> = {};
  for (const [k, v] of Object.entries(saved)) {
    if (busy(k) || (errs[k] && !same(form[k], v))) {
      if (errs[k]) next[k] = errs[k];
    } else out[k] = v;
  }
  for (const [k, e] of Object.entries(saved.hotkey_errors ?? {})) if (!busy(k) && !(k in next)) next[k] = e;
  return { form: out as T, errs: next };
}
