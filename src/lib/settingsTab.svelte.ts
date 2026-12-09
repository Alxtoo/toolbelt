// Settings' current sub-section (General, Appearance…), remembered across restarts. A UI convenience: localStorage, read
// and written inside try/catch; losing it only opens General. Other pages and windows pick one with `showTab` (the
// flyout through open_main's view "settings:<tab>").
const KEY = 'settings-tab';

function read(): string {
  try {
    return localStorage.getItem(KEY) ?? '';
  } catch {
    return '';
  }
}

export const settingsTab = $state({ id: read() });

export function showTab(id: string) {
  settingsTab.id = id;
  try {
    localStorage.setItem(KEY, id);
  } catch {
    // not remembered: fine
  }
}
