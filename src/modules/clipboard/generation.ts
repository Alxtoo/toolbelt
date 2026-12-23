// Search results belong to the query and filter they were asked for (a generation). A reply for an older generation, or
// older than one already shown, is dropped; the keyboard never acts on the rows of a previous search. Tested by
// scripts/generation.test.mjs.
export function generations<T>(show: (result: T, first: boolean) => void) {
  let gen = 0;
  let asked = 0;
  let shown = 0; // the newest request already shown
  let ready = false; // the current generation's results are on screen
  let waiting: (() => void) | null = null;

  return {
    /** Loads results. `fresh`: for a new query, filter or opening; else a reload of the same one. */
    async load(get: () => Promise<T>, fresh: boolean) {
      if (fresh) {
        gen++;
        ready = false;
        waiting = null;
      }
      const [mine, n] = [gen, ++asked];
      let result: T;
      try {
        result = await get();
      } catch (e) {
        if (mine !== gen) return; // nobody waits for it any more
        if (n === asked) waiting = null;
        throw e;
      }
      if (mine !== gen || n < shown) return;
      shown = n;
      const first = !ready;
      ready = true;
      show(result, first);
      const act = waiting;
      waiting = null;
      act?.();
    },
    /** The rows on screen answer the current query: Delete, pin and the arrows do nothing otherwise. */
    ready: () => ready,
    /** Enter: now, or once the current results are shown; forgotten if the query changes first. */
    whenReady(act: () => void) {
      if (ready) act();
      else waiting = act;
    },
  };
}
