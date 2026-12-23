// Snippets (CB-12): the draft being written and the two-step deletion. Pure: tested by scripts/snippets.test.mjs.

/** The snippet being written (`id` null: a new one). `saving`: its save is running, so it can't be changed. It is kept
 *  on the draft, which outlives the view that shows it. */
export type Draft = { id: number | null; name: string; text: string; saving?: boolean };

export function drafts(get: () => Draft | null, set: (d: Draft | null) => void) {
  let asked = 0;
  return {
    /** Opens a draft, or closes it (null). An edit still waiting for its text is forgotten. */
    open(d: Draft | null) {
      asked++;
      set(d);
    },
    /** Edits a saved snippet once its text is read, unless a draft was opened (or another one asked for) meanwhile. */
    async edit(id: number, name: string, read: () => Promise<string>) {
      const n = ++asked;
      let text: string;
      try {
        text = await read();
      } catch (e) {
        if (n === asked) throw e;
        return;
      }
      if (n === asked && !get()) set({ id, name, text });
    },
    /** Saves the draft and closes it; returns the snippet's id, or null if there is nothing to do (one save at a time).
     *  A failed save keeps the draft. */
    async save(write: (d: Draft) => Promise<number>): Promise<number | null> {
      const d = get();
      if (!d || d.saving) return null;
      d.saving = true;
      try {
        const id = await write(d);
        if (get() === d) set(null);
        return id;
      } finally {
        d.saving = false;
      }
    },
  };
}

/** Deletion takes two presses on the same item within `wait` ms; `show` hears which item is armed. */
export function twoStep<K>(show: (armed: K | null) => void, wait = 3000) {
  let armed: K | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const set = (id: K | null) => {
    clearTimeout(timer);
    armed = id;
    show(id);
    if (id !== null) timer = setTimeout(() => set(null), wait);
  };
  return {
    /** True: delete it now. A key held down (`repeat`) neither arms nor confirms. */
    press(id: K, repeat = false): boolean {
      if (repeat) return false;
      const confirmed = armed === id;
      set(confirmed ? null : id);
      return confirmed;
    },
    /** Another item was selected. */
    cancel: () => set(null),
  };
}
