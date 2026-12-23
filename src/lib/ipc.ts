// Every call to Rust goes through this `invoke`: Tauri's own, which also remembers the command of the last refusals, so
// that one nobody caught can be named in the log (LG-1). Tested by scripts/ipc.test.mjs.
import { invoke as call, type InvokeArgs } from '@tauri-apps/api/core';

/** The last refusals, newest first. In this page's memory only: the reason itself is never sent or logged. */
const refused: { reason: unknown; cmd: string }[] = [];

export function invoke<T>(cmd: string, args?: InvokeArgs): Promise<T> {
  return call<T>(cmd, args).catch((reason) => {
    refused.unshift({ reason, cmd });
    refused.length = Math.min(refused.length, 20);
    throw reason;
  });
}

/** What `log_frontend_error` takes. No message, ever: it can quote user content. Rust checks every field again. */
export type Report = { kind: string; at: string } | { kind: 'acl' | 'error'; at: ''; command: string };

/** An uncaught script error; null for Chromium's harmless "ResizeObserver loop…" notice. */
export function scriptError(e: Pick<ErrorEvent, 'error' | 'message' | 'filename' | 'lineno' | 'colno'>): Report | null {
  if (!e.error && /^ResizeObserver loop/.test(e.message)) return null;
  return { kind: String(e.error?.name ?? 'Error'), at: `${e.filename?.match(/\/(assets\/[^/]+)$/)?.[1] ?? '?'}:${e.lineno}:${e.colno}` };
}

/** An unhandled rejection: a command Rust refused, or a script error in async code. */
export function rejection(reason: unknown): Report {
  // Refusals are mostly plain strings, so two commands failing alike can be mixed up; each is named once.
  const i = refused.findIndex((r) => Object.is(r.reason, reason));
  if (i >= 0) {
    const [{ cmd }] = refused.splice(i, 1);
    // Tauri's wording: "Command x not allowed by ACL" (release), "x not allowed…" (debug).
    const acl = typeof reason === 'string' && (reason === `Command ${cmd} not allowed by ACL` || reason.startsWith(`${cmd} not allowed`));
    return { kind: acl ? 'acl' : 'error', at: '', command: cmd };
  }
  if (!(reason instanceof Error)) return { kind: typeof reason, at: '?' };
  const frame = reason.stack?.split('\n').find((l) => /:\d+:\d+/.test(l));
  return { kind: reason.name, at: frame?.match(/\/(assets\/[^/\s]+:\d+:\d+)\)?\s*$/)?.[1] ?? '?' };
}
