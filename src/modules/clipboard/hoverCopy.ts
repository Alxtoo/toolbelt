// Hover = copy (CB-8): a row is copied once the pointer has rested on it, a click copies at once. Copies run one at a
// time and only the last one asked for waits its turn, so a slow image never lands after a newer text. `done` hears of
// every copy that ran (`error` null: it worked), `picked` of a clicked one that worked. Tested by
// scripts/hover-copy.test.mjs.
export function hoverCopy<K>(
  copy: (id: K) => Promise<unknown>,
  { done, picked, delay = 120 }: { done: (id: K, error: string | null) => void; picked: () => void; delay?: number },
) {
  let over: K | null = null;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let running: K | null = null;
  let next: K | null = null;
  let clicked: K | null = null;

  const leave = () => (clearTimeout(timer), (over = null));

  async function request(id: K) {
    next = id === running ? null : id; // back on the row being copied: whatever waited behind it is outdated
    if (running !== null) return;
    while (next !== null) {
      const now: K = next;
      running = now;
      next = null;
      const error = await copy(now).then(() => null, (e) => String(e));
      running = null;
      done(now, error);
      if (clicked === now) {
        clicked = null;
        if (error === null) picked();
      }
    }
  }

  return {
    /** The pointer is on this row (repeated calls for the same row don't restart its delay). */
    enter(id: K) {
      if (id === over || clicked !== null) return; // a clicked row stays the last word
      leave();
      over = id;
      timer = setTimeout(() => request(id), delay);
    },
    leave,
    click(id: K) {
      clearTimeout(timer);
      clicked = id;
      request(id);
    },
    /** The menu closed: a row still waiting for its delay isn't copied, one that rested long enough is. */
    reset() {
      leave();
      clicked = null;
    },
  };
}

/** Whether the pointer has moved, by each event it causes. `still`: the menu opened right under it (only on a small screen)
 *  and it hasn't moved since, so events at the place it is first seen don't count. */
export function pointer(still: boolean) {
  let at: [number, number] | null = null;
  return (e: { screenX: number; screenY: number }): boolean => {
    at ??= [e.screenX, e.screenY];
    if (e.screenX !== at[0] || e.screenY !== at[1]) still = false;
    return !still;
  };
}
