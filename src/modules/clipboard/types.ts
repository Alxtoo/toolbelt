export interface Clip {
  id: number;
  kind: 'text' | 'html' | 'files' | 'image';
  text: string; // truncated preview; full text via clip_detail
  pinned: boolean;
  created_at: number;
  collections: number[];
}

export interface Collection {
  id: number;
  name: string;
  count: number;
}

export const kindLabel: Record<Clip['kind'], string> = { text: 'Text', html: 'HTML', files: 'Files', image: 'Image' };

/** One-line title for lists. */
export const title = (c: Clip) => c.text.replace(/\s+/g, ' ').trim().slice(0, 200);
