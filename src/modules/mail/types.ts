import { invoke } from '@tauri-apps/api/core';

export interface Code {
  code: string; // '' once expired (wiped on the Rust side)
  sender: string;
  at: number;
}

export interface MailStatus {
  configured: boolean;
  email: string;
  state: 'off' | 'connecting' | 'connected' | 'error';
  error_message: string;
  codes: Code[];
  read: number; // new emails read this session
}

export const TTL_MS = 10 * 60_000;

export const status = () => invoke<MailStatus>('mail_status');
export const copy = (c: Code) => invoke('mail_copy', { at: c.at });

/** Share of the 10 min left, 1 → 0. */
export const remaining = (c: Code, now: number) => Math.max(0, Math.min(1, 1 - (now - c.at) / TTL_MS));
export const live = (c: Code, now: number) => c.code !== '' && remaining(c, now) > 0;

export const stateLabel: Record<MailStatus['state'], string> = {
  off: 'Off',
  connecting: 'Connecting…',
  connected: 'Connected',
  error: 'Error',
};
