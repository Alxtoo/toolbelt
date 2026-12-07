import { invoke } from '@tauri-apps/api/core';
import { serial } from './autosave';
import type { Settings } from './types';

const one = serial();

/** Saves only the given fields (Rust applies them to the current config under its lock), one save at a time and in
 * call order, so no save undoes another. Resolves to the saved settings; rejects with { field: message } ("_": general). */
export const saveSettings = (patch: Partial<Settings>) => one(() => invoke<Settings>('save_settings', { patch }));
