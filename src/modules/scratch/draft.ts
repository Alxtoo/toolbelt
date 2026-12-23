// The scratchpad / note text between the database and its editor. The rule (SP-1): nothing is saved, and nothing can be
// typed, before a read succeeded, so a save never replaces text that was never shown here; and a late answer never
// replaces what was typed. Pure: tested by scripts/scratch-draft.test.mjs.
export interface DraftIo {
  /** The note, null for the scratchpad: its editors in this window share what isn't saved yet. */
  id: number | null;
  read(): Promise<string>;
  write(text: string): Promise<unknown>;
  /** The text read; `first` the first time (the editor may start). */
  show(text: string, first: boolean): void;
  /** '' clears it. */
  error(message: string): void;
  /** The user is in the editor: an update from the other surface waits. */
  typing(): boolean;
}

/** One note's typed text on its way to the database. It outlives the editor: a refused text is only here. */
interface Unsaved {
  text: string | null; // null: everything typed is saved
  error: string; // why the last save of `text` failed
  saving: Promise<boolean> | null;
  tell: (error: string) => void; // the editor now open on it
}
const unsaved = new Map<number | null, Unsaved>();
const quiet = () => {};

/** The note was deleted: its text goes too, and never shows in a later note with the same id. */
export const forget = (id: number) => void unsaved.delete(id);

export function draft(io: DraftIo, wait = 500) {
  let ready = false;
  let closed = false;
  let seq = 0;
  // Typed text is kept outside Svelte's state: a teardown (switching notes) sees state as it was before the batch that
  // caused it, so an edit landing in that same batch would be missed by the flush on destroy.
  const mine: Unsaved = unsaved.get(io.id) ?? { text: null, error: '', saving: null, tell: quiet };
  unsaved.set(io.id, mine);
  mine.tell = io.error;
  let timer: ReturnType<typeof setTimeout> | undefined;

  /** Writes until the latest text is saved, one write after another. A refused text isn't tried twice. */
  async function write(): Promise<boolean> {
    while (mine.text !== null) {
      const text = mine.text;
      let error: string | null = null;
      try {
        await io.write(text);
      } catch (err) {
        error = String(err);
      }
      if (mine.text !== text) continue; // typed again meanwhile
      mine.error = error ?? '';
      mine.tell(mine.error);
      if (error !== null) return false;
      mine.text = null;
    }
    return true;
  }

  /** Saves what isn't yet, now. True: the latest typed text is saved. False: refused, it must stay on screen. */
  function save(): Promise<boolean> {
    clearTimeout(timer);
    if (mine.saving) return mine.saving; // on its way: it goes on to the latest text
    const run = write();
    mine.saving = run;
    void run.finally(() => (mine.saving = null));
    return run;
  }

  return {
    save,
    /** Reads the text: at first, on Retry, and when the other surface changed it. Only the latest answer lands. */
    async load() {
      const n = ++seq;
      let t = mine.text; // typed here and not saved: newer than the database's
      if (ready || t === null) {
        try {
          t = await io.read();
        } catch (err) {
          if (ready) throw err;
          if (n === seq && !closed) io.error(String(err));
          return;
        }
      }
      if (closed || n !== seq || (ready && (mine.text !== null || io.typing()))) return;
      const first = !ready;
      ready = true;
      if (first) io.error(mine.text === null ? '' : mine.error);
      io.show(mine.text ?? t!, first);
    },
    edit(text: string) {
      if (!ready) return;
      mine.text = text;
      clearTimeout(timer);
      timer = setTimeout(save, wait);
    },
    /** Flushes a pending edit; no answer lands afterwards. A text that can't be saved waits for the next editor. */
    close() {
      closed = true;
      if (mine.tell === io.error) mine.tell = quiet;
      return save();
    },
  };
}
