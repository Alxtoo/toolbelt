export interface Clip {
  id: number;
  kind: 'text' | 'html' | 'files' | 'image';
  text: string; // truncated preview; full text via clip_detail
  pinned: boolean;
  created_at: number;
  collections: number[];
  found: string | null; // the search matched the text in this image: an excerpt of it (CB-10)
}

/** A ready-made text (CB-12). */
export interface Snippet {
  id: number;
  name: string;
  preview: string; // its start; full text via snippet_get
  readable: boolean;
}

export interface Collection {
  id: number;
  name: string;
  count: number;
}

export const kindLabel: Record<Clip['kind'], string> = { text: 'Text', html: 'HTML', files: 'Files', image: 'Image' };

/** One-line title for lists. */
export const title = (c: Pick<Clip, 'text'>) => c.text.replace(/\s+/g, ' ').trim().slice(0, 200);
