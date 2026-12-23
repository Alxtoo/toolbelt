import { mount } from 'svelte';
import { getCurrentWebviewWindow } from '@tauri-apps/api/webviewWindow';
import { invoke, rejection, scriptError, type Report } from './lib/ipc';
import { listen } from '@tauri-apps/api/event';
import { applyLook, enabled, type Settings } from './lib/types';
import './app.css';
import { needsRenderer } from './modules/scratch/syntax';

// LG-1: uncaught errors and unhandled rejections go to the log as their type and script location, or the refused
// command's name, never the message (it can quote user content); Rust checks every field again.
const report = (r: Report | null) => r && invoke('log_frontend_error', { ...r }).catch(() => {});
window.addEventListener('error', (e) => report(scriptError(e)));
window.addEventListener('unhandledrejection', (e) => report(rejection(e.reason)));

const win = getCurrentWebviewWindow();
const isMain = win.label === 'main';
if (!isMain) document.body.classList.add(win.label); // flyout | quick
// Theme and glass follow every save and Windows' transparency switch, in every window.
listen<Settings>('settings-changed', (e) => applyLook(e.payload));
invoke<Settings>('get_settings').then(applyLook);
// WebView2 keeps animating hidden or minimized windows (and reports them visible): Rust says when this one is shown.
const hidden = (h: boolean) => {
  document.documentElement.toggleAttribute('data-hidden', h);
  document.dispatchEvent(new Event('window-shown')); // tickers (timers/types.ts) stop or restart
};
// Main window only: once first shown and idle, load the scratchpad editor chunk (and the math/table renderer if the
// scratchpad needs it) so the page opens at once (SP-3).
if (isMain) {
  const prefetch = () => {
    if (document.documentElement.hasAttribute('data-hidden')) return;
    document.removeEventListener('window-shown', prefetch);
    const load = async () => {
      await import('./modules/scratch/editor');
      if (needsRenderer(await invoke<string>('scratch_get'))) await import('./modules/scratch/markdown');
    };
    invoke<Settings>('get_settings').then((s) => {
      if (enabled(s, 'scratch')) requestIdleCallback(() => void load().catch(() => {}), { timeout: 5000 });
    });
  };
  document.addEventListener('window-shown', prefetch);
}
hidden(true);
win.listen<boolean>('window-visible', (e) => hidden(!e.payload));
Promise.all([win.isVisible(), win.isMinimized()]).then(([v, m]) => hidden(!v || m));
// HTML5 drops reach the page (dragDropEnabled off, for scratchpad images): a file dropped elsewhere must not navigate the app away.
for (const t of ['dragover', 'drop']) window.addEventListener(t, (e) => e.preventDefault());
// Each window loads only its own UI (and CSS): the flyout never parses Settings, Overview or the module pages.
const page = { flyout: () => import('./Flyout.svelte'), quick: () => import('./Quick.svelte') }[win.label] ?? (() => import('./Main.svelte'));
page().then((m) => mount(m.default, { target: document.getElementById('app')! }));
