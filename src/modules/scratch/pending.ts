// Where a delayed insertion lands (an image paste or drop waits on file reads and IPC; audit M8). The target range is
// reserved in the editor state and mapped through every edit made while it waits; an edit that touches it collapses
// it to its start, so the insertion never replaces text it wasn't meant to. A new state (another note) forgets it.
// Only @codemirror/state, so node can test it (scripts/scratch-pending.test.mjs).
import { StateEffect, StateField, type EditorState } from '@codemirror/state';

export interface Span {
  from: number;
  to: number;
}

const add = StateEffect.define<{ id: number; span: Span }>();
const remove = StateEffect.define<number>();

export const pending = StateField.define<Map<number, Span>>({
  create: () => new Map(),
  update(spans, tr) {
    if (!tr.docChanged && !tr.effects.length) return spans;
    const next = new Map<number, Span>();
    for (const [id, { from, to }] of spans) {
      const f = tr.changes.mapPos(from, -1);
      next.set(id, { from: f, to: tr.changes.touchesRange(from, to) ? f : tr.changes.mapPos(to, -1) });
    }
    for (const e of tr.effects) {
      if (e.is(add)) next.set(e.value.id, e.value.span);
      else if (e.is(remove)) next.delete(e.value);
    }
    return next;
  },
});

let seq = 0;
/** A new reservation: dispatch `effect`, later read the mapped range with `spanOf(state, id)`. */
export function reserve(span: Span) {
  const id = ++seq;
  return { id, effect: add.of({ id, span }) };
}
/** The reserved range now, or undefined once released or when the state was replaced. */
export const spanOf = (s: EditorState, id: number) => s.field(pending, false)?.get(id);
export const release = (id: number) => remove.of(id);
