import type { Component, ComponentProps } from 'svelte';
import Icon from './lib/Icon.svelte';
import ClipboardPage from './modules/clipboard/Page.svelte';
import TimersPage from './modules/timers/Page.svelte';
import MailPage from './modules/mail/Page.svelte';
import MediaPage from './modules/media/Page.svelte';
import ScratchPage from './modules/scratch/Page.svelte';
import ColorsPage from './modules/colors/Page.svelte';
import ConvertPage from './modules/convert/Page.svelte';

export interface ModuleDef {
  id: string; // matches the Rust module / config key
  name: string; // sidebar / Settings label
  icon: ComponentProps<typeof Icon>['name'];
  Page?: Component; // no Page: no sidebar entry (still listed in Settings)
}

// One line per module: its sidebar entry and page. The flyout and the Overview place each module's Card explicitly.
export const modules: ModuleDef[] = [
  { id: 'clipboard', name: 'Clipboard', icon: 'clipboard', Page: ClipboardPage },
  { id: 'timers', name: 'Timers', icon: 'clock', Page: TimersPage },
  { id: 'mail', name: 'Codes', icon: 'key-round', Page: MailPage },
  { id: 'media', name: 'Media', icon: 'music', Page: MediaPage },
  { id: 'scratch', name: 'Scratchpad', icon: 'notebook', Page: ScratchPage },
  { id: 'colors', name: 'Colors', icon: 'palette', Page: ColorsPage },
  { id: 'convert', name: 'Convert', icon: 'convert', Page: ConvertPage },
  { id: 'ocr', name: 'Screenshot OCR', icon: 'scan-text' },
  { id: 'awake', name: 'Keep awake', icon: 'coffee' },
];
