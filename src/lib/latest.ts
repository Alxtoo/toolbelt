// Drives a slow backend live from a slider (the island's volume): sends the latest value at most once per `gap` ms,
// one call at a time (calls never overtake each other), values in between are dropped and the last one always goes.
// `send` handles its own errors. Tested by scripts/latest.test.mjs.
export function latest<T>(send: (v: T) => Promise<unknown>, gap = 50): (v: T) => void {
  let want: { v: T } | null = null;
  let busy = false;
  let last = -Infinity;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const schedule = () => {
    if (!timer && !busy && want) timer = setTimeout(run, Math.max(0, last + gap - Date.now()));
  };
  const run = async () => {
    timer = undefined;
    const { v } = want!;
    want = null;
    busy = true;
    last = Date.now();
    await send(v).catch(() => {});
    busy = false;
    schedule();
  };
  return (v) => {
    want = { v };
    schedule();
  };
}
