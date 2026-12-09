// Icon names for lib/Icon.svelte -> Fluent UI System Icons (MIT, Microsoft) base names, regular style. A new icon also
// goes in Icon.svelte's glob list (scripts/icons-fluent.test.mjs checks both agree).
export const icons = {
  text: 'text_align_left',
  html: 'code',
  files: 'document_copy',
  image: 'image',
  pin: 'pin',
  gear: 'settings',
  open: 'open',
  x: 'dismiss',
  copy: 'copy',
  plus: 'add',
  edit: 'edit',
  folder: 'folder',
  clock: 'clock',
  mail: 'mail',
  'key-round': 'key',
  'shield-check': 'shield_task',
  music: 'music_note_2',
  play: 'play',
  pause: 'pause',
  prev: 'previous',
  next: 'next',
  clipboard: 'clipboard',
  overview: 'grid',
  coffee: 'drink_coffee',
  'scan-text': 'scan_text',
  pipette: 'eyedropper',
  notebook: 'notebook',
  palette: 'color',
  convert: 'arrow_swap',
  download: 'arrow_download',
  refresh: 'arrow_clockwise',
  'nav-close': 'panel_left_contract',
  'nav-open': 'panel_left_expand',
  save: 'save',
  note: 'document_text',
  alarm: 'clock_alarm',
  book: 'book_open',
  check: 'checkmark',
  grip: 're_order_dots_vertical',
  hide: 'eye_off',
  half: 'layout_column_two',
  full: 'rectangle_landscape',
  customize: 'options',
  info: 'info',
} as const;

export type IconName = keyof typeof icons;

/** The design size nearest to `target` device px; a tie goes to the larger. */
export function nearest(sizes: number[], target: number): number {
  return sizes.reduce((a, b) => {
    const da = Math.abs(a - target), db = Math.abs(b - target);
    return db < da || (db === da && b > a) ? b : a;
  });
}
