// Per-user UI conveniences (sidebar state, pane widths) in localStorage. Storage can be missing or throw:
// then the default is used and nothing is saved.
const PREFIX = 'toolbelt.';

export function load<T>(key: string, fallback: T): T {
  try {
    const v = localStorage.getItem(PREFIX + key);
    return v === null ? fallback : (JSON.parse(v) as T);
  } catch {
    return fallback;
  }
}

export function save(key: string, value: unknown) {
  try {
    localStorage.setItem(PREFIX + key, JSON.stringify(value));
  } catch {
    // not persisted; fine for a UI convenience
  }
}
