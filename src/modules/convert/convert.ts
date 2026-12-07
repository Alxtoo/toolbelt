// Unit and time-zone converter: pure TS + Intl, no network. `convert('10 km to mi')` -> { display: '6.21 mi', copy: '6.21 mi' }.

export interface Conversion {
  display: string; // shown after "="
  copy: string; // what Copy puts on the clipboard
}

// ---------- units ----------

type Dim = 'length' | 'mass' | 'temp' | 'volume' | 'speed' | 'area' | 'data' | 'duration';
interface Unit {
  dim: Dim;
  sym: string; // shown in results
  k: number; // factor to the dimension's base unit (temperature: unused)
  aliases: string[]; // other accepted spellings, as defined (plurals not listed)
}

const units = new Map<string, Unit>();
const defined: Unit[] = []; // definition order, for the reference panel
/** Registers a unit: its symbol, then aliases. Word aliases (3+ letters, no 's'/'/' at the end) also get a plural. */
function def(dim: Dim, k: number, sym: string, ...aliases: string[]) {
  const u = { dim, sym, k, aliases };
  defined.push(u);
  for (const a of [sym, ...aliases]) {
    const key = a.toLowerCase();
    units.set(key, u);
    if (key.length > 2 && /[a-z]$/.test(key) && !key.endsWith('s')) units.set(key + 's', u);
  }
}

// length (m)
def('length', 0.001, 'mm', 'millimeter', 'millimetre');
def('length', 0.01, 'cm', 'centimeter', 'centimetre');
def('length', 1, 'm', 'meter', 'metre');
def('length', 1000, 'km', 'kilometer', 'kilometre');
def('length', 0.0254, 'in', 'inch', 'inches', '"');
def('length', 0.3048, 'ft', 'foot', 'feet', "'");
def('length', 0.9144, 'yd', 'yard');
def('length', 1609.344, 'mi', 'mile');
def('length', 1852, 'nmi', 'nautical mile');
// mass (kg)
def('mass', 1e-6, 'mg', 'milligram');
def('mass', 0.001, 'g', 'gram', 'gramme');
def('mass', 1, 'kg', 'kilogram', 'kilo');
def('mass', 1000, 't', 'tonne', 'metric ton');
def('mass', 0.028349523125, 'oz', 'ounce');
def('mass', 0.45359237, 'lb', 'lbs', 'pound');
def('mass', 6.35029318, 'st', 'stone');
// temperature (special-cased)
def('temp', 1, '°C', 'c', 'celsius', 'degc', 'degrees celsius', 'deg c');
def('temp', 1, '°F', 'f', 'fahrenheit', 'degf', 'degrees fahrenheit', 'deg f');
def('temp', 1, 'K', 'kelvin');
// volume (L)
def('volume', 0.001, 'ml', 'milliliter', 'millilitre', 'cm3', 'cc');
def('volume', 0.01, 'cl', 'centiliter', 'centilitre');
def('volume', 0.1, 'dl', 'deciliter', 'decilitre');
def('volume', 1, 'L', 'l', 'liter', 'litre');
def('volume', 1000, 'm³', 'm3', 'cubic meter', 'cubic metre');
def('volume', 0.00492892159375, 'tsp', 'teaspoon');
def('volume', 0.01478676478125, 'tbsp', 'tablespoon');
def('volume', 0.0295735295625, 'fl oz', 'floz', 'fluid ounce');
def('volume', 0.2365882365, 'cup');
def('volume', 0.473176473, 'pt', 'pint');
def('volume', 0.946352946, 'qt', 'quart');
def('volume', 3.785411784, 'gal', 'gallon');
// speed (m/s)
def('speed', 1, 'm/s', 'mps', 'meters per second');
def('speed', 1 / 3.6, 'km/h', 'kmh', 'kph', 'kmph', 'kilometers per hour');
def('speed', 0.44704, 'mph', 'mi/h', 'miles per hour');
def('speed', 1852 / 3600, 'kn', 'kt', 'knot');
def('speed', 0.3048, 'ft/s', 'fps');
// area (m²)
def('area', 1e-6, 'mm²', 'mm2', 'sq mm');
def('area', 1e-4, 'cm²', 'cm2', 'sq cm');
def('area', 1, 'm²', 'm2', 'sq m', 'sqm', 'square meter', 'square metre');
def('area', 1e6, 'km²', 'km2', 'sq km', 'square kilometer', 'square kilometre');
def('area', 1e4, 'ha', 'hectare');
def('area', 4046.8564224, 'acre', 'ac');
def('area', 0.00064516, 'in²', 'in2', 'sq in', 'square inch', 'square inches');
def('area', 0.09290304, 'ft²', 'ft2', 'sq ft', 'sqft', 'square foot', 'square feet');
def('area', 0.83612736, 'yd²', 'yd2', 'sq yd', 'square yard');
def('area', 2589988.110336, 'mi²', 'mi2', 'sq mi', 'square mile');
// data (bytes). Input is case-insensitive, so "mb" is a megabyte; bits are spelled out ("mbit").
def('data', 1 / 8, 'bit');
def('data', 1, 'B', 'byte');
for (const [i, p] of ['K', 'M', 'G', 'T', 'P'].entries()) {
  const name = ['kilo', 'mega', 'giga', 'tera', 'peta'][i];
  def('data', 1000 ** (i + 1), `${p}B`, `${name}byte`);
  def('data', 1024 ** (i + 1), `${p}iB`, `${name.slice(0, 2)}bibyte`);
  def('data', 1000 ** (i + 1) / 8, `${p.toLowerCase()}bit`, `${name}bit`);
}
// duration (s)
def('duration', 0.001, 'ms', 'millisecond');
def('duration', 1, 's', 'sec', 'second');
def('duration', 60, 'min', 'mins', 'minute');
def('duration', 3600, 'h', 'hr', 'hrs', 'hour');
def('duration', 86400, 'd', 'day');
def('duration', 604800, 'wk', 'week');
def('duration', 31557600, 'yr', 'year'); // Julian year (365.25 d)

export const dimNames: Record<Dim, string> = {
  length: 'Length', mass: 'Mass', temp: 'Temperature', volume: 'Volume', speed: 'Speed', area: 'Area', data: 'Data', duration: 'Duration',
};

/** Reference panel: every unit category with its units and accepted aliases, straight from the table above. */
export function unitTable(): { dim: Dim; name: string; units: { sym: string; aliases: string[] }[] }[] {
  return (Object.keys(dimNames) as Dim[]).map((dim) => ({
    dim,
    name: dimNames[dim],
    units: defined.filter((u) => u.dim === dim).map((u) => ({ sym: u.sym, aliases: u.aliases })),
  }));
}

const unit = (s: string) => units.get(s.trim().toLowerCase().replace(/\s+/g, ' ').replace(/^°\s*/, 'deg'));

const toKelvin: Record<string, (v: number) => number> = { '°C': (v) => v + 273.15, '°F': (v) => ((v - 32) * 5) / 9 + 273.15, K: (v) => v };
const fromKelvin: Record<string, (v: number) => number> = { '°C': (v) => v - 273.15, '°F': (v) => ((v - 273.15) * 9) / 5 + 32, K: (v) => v };

/** Rounds for display: 2 decimals from 1 up, 3 significant digits below, exponent outside 1e-6..1e15. No float noise. */
export function fmt(v: number): string {
  const a = Math.abs(v);
  if (a !== 0 && (a >= 1e15 || a < 1e-6)) return v.toExponential(2).replace(/\.?0+e/, 'e');
  const n = a >= 1 ? Math.round(v * 100) / 100 : Number(v.toPrecision(3));
  return String(n === 0 ? 0 : n); // no "-0"
}

// shortcut: "," is only a thousands separator ("1,5 km" reads as 15), add locale-aware decimals if French-style input is wanted.
const NUM = String.raw`(-?(?:\d[\d,_]*(?:\.\d+)?|\.\d+))`;
const unitRe = new RegExp(`^${NUM}\\s*(.+)$`, 'i');
const kwRe = /\s+(?:to|in|into|as|=)(?=\s)/gi; // lookahead: "sq in to in²" must also find " to"

function convertUnits(q: string): Conversion | null {
  const m = unitRe.exec(q);
  if (!m) return null;
  const v = Number(m[1].replace(/[,_]/g, ''));
  // Units can contain a keyword ("sq in", "10 in to cm"): try each keyword position until both sides are units.
  let from: Unit | undefined, to: Unit | undefined;
  for (const k of m[2].matchAll(kwRe)) {
    [from, to] = [unit(m[2].slice(0, k.index)), unit(m[2].slice(k.index + k[0].length))];
    if (from && to) break;
  }
  if (!from || !to || from.dim !== to.dim || !Number.isFinite(v)) return null;
  const r = from.dim === 'temp' ? fromKelvin[to.sym](toKelvin[from.sym](v)) : (v * from.k) / to.k;
  if (!Number.isFinite(r)) return null;
  const text = `${fmt(r)} ${to.sym}`;
  return { display: text, copy: text };
}

// ---------- time zones ----------

// Names Intl doesn't know as a city (IANA's own cities, e.g. "paris" or "new york", are found automatically).
// Abbreviations map to a DST-aware zone, so "CET" in July means Paris summer time.
const zoneAliases: Record<string, string> = {
  utc: 'UTC', gmt: 'UTC', z: 'UTC',
  cet: 'Europe/Paris', cest: 'Europe/Paris', wet: 'Europe/Lisbon', west: 'Europe/Lisbon', eet: 'Europe/Athens', eest: 'Europe/Athens',
  bst: 'Europe/London', msk: 'Europe/Moscow', ist: 'Asia/Kolkata', jst: 'Asia/Tokyo', kst: 'Asia/Seoul', hkt: 'Asia/Hong_Kong',
  sgt: 'Asia/Singapore', aest: 'Australia/Sydney', aedt: 'Australia/Sydney', nzst: 'Pacific/Auckland', nzdt: 'Pacific/Auckland',
  et: 'America/New_York', est: 'America/New_York', edt: 'America/New_York',
  ct: 'America/Chicago', cst: 'America/Chicago', cdt: 'America/Chicago',
  mt: 'America/Denver', mst: 'America/Denver', mdt: 'America/Denver',
  pt: 'America/Los_Angeles', pst: 'America/Los_Angeles', pdt: 'America/Los_Angeles',
  nyc: 'America/New_York', ny: 'America/New_York', washington: 'America/New_York', boston: 'America/New_York', miami: 'America/New_York',
  la: 'America/Los_Angeles', sf: 'America/Los_Angeles', 'san francisco': 'America/Los_Angeles', seattle: 'America/Los_Angeles',
  'silicon valley': 'America/Los_Angeles', 'mexico': 'America/Mexico_City', montreal: 'America/Toronto', 'washington dc': 'America/New_York',
  beijing: 'Asia/Shanghai', china: 'Asia/Shanghai', mumbai: 'Asia/Kolkata', delhi: 'Asia/Kolkata', 'new delhi': 'Asia/Kolkata',
  bangalore: 'Asia/Kolkata', india: 'Asia/Kolkata', japan: 'Asia/Tokyo', korea: 'Asia/Seoul', uk: 'Europe/London',
  munich: 'Europe/Berlin', frankfurt: 'Europe/Berlin', hamburg: 'Europe/Berlin', barcelona: 'Europe/Madrid', milan: 'Europe/Rome',
  geneva: 'Europe/Zurich', lyon: 'Europe/Paris', marseille: 'Europe/Paris', france: 'Europe/Paris', germany: 'Europe/Berlin',
  'st petersburg': 'Europe/Moscow', 'saint petersburg': 'Europe/Moscow', 'rio': 'America/Sao_Paulo', 'rio de janeiro': 'America/Sao_Paulo',
  'cape town': 'Africa/Johannesburg', 'tel aviv': 'Asia/Jerusalem', 'abu dhabi': 'Asia/Dubai', 'kyiv': 'Europe/Kyiv',
};

/** Reference panel: alias -> IANA zone, grouped by zone. */
export function zoneAliasTable(): { tz: string; aliases: string[] }[] {
  const by = new Map<string, string[]>();
  for (const [a, tz] of Object.entries(zoneAliases)) by.set(tz, [...(by.get(tz) ?? []), a]);
  return [...by].map(([tz, aliases]) => ({ tz, aliases }));
}

interface Zone {
  label: string;
  tz?: string; // IANA zone (DST-aware)
  offset?: number; // fixed UTC offset in minutes (UTC+N input)
}

let cityIndex: Map<string, string> | undefined;
/** "new york" -> "America/New_York", from the engine's own zone list (last path segment). */
function cities(): Map<string, string> {
  if (!cityIndex) {
    cityIndex = new Map();
    const all = (Intl as { supportedValuesOf?: (k: string) => string[] }).supportedValuesOf?.('timeZone') ?? [];
    for (const tz of all) cityIndex.set(tz.split('/').pop()!.replace(/_/g, ' ').toLowerCase(), tz);
  }
  return cityIndex;
}

const validTz = (tz: string) => {
  try {
    return new Intl.DateTimeFormat('en-US', { timeZone: tz }).resolvedOptions().timeZone;
  } catch {
    return null;
  }
};
const pretty = (tz: string) => (tz === 'UTC' ? 'UTC' : tz.split('/').pop()!.replace(/_/g, ' '));

export function zone(input: string): Zone | null {
  const s = input.trim().toLowerCase().replace(/\s+/g, ' ');
  if (!s) return null;
  if (s === 'local' || s === 'here') {
    const tz = Intl.DateTimeFormat().resolvedOptions().timeZone;
    return { label: 'local', tz };
  }
  const off = /^(?:utc|gmt)\s*([+-])\s*(\d{1,2})(?::?(\d{2}))?$/.exec(s);
  if (off) {
    const [h, m] = [Number(off[2]), Number(off[3] ?? 0)];
    if (h > 14 || m > 59) return null;
    const label = `UTC${off[1]}${h}${m ? ':' + String(m).padStart(2, '0') : ''}`;
    return { label, offset: (off[1] === '-' ? -1 : 1) * (h * 60 + m) };
  }
  const alias = Object.hasOwn(zoneAliases, s) ? zoneAliases[s] : undefined; // own keys only: "constructor" is no zone
  if (alias) return { label: s.length <= 4 ? s.toUpperCase() : s.replace(/\b\w/g, (c) => c.toUpperCase()), tz: alias };
  const city = cities().get(s);
  if (city) return { label: pretty(city), tz: city };
  if (s.includes('/')) {
    const tz = validTz(s.replace(/ /g, '_'));
    if (tz) return { label: pretty(tz), tz };
  }
  return null;
}

/** Offset (minutes) of `z` from UTC at instant `utc` (ms). */
function offsetAt(z: Zone, utc: number): number {
  if (z.offset !== undefined) return z.offset;
  const parts = new Intl.DateTimeFormat('en-US', {
    timeZone: z.tz, hourCycle: 'h23', year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: 'numeric',
  }).formatToParts(new Date(utc));
  const p = (t: string) => Number(parts.find((x) => x.type === t)!.value);
  const wall = Date.UTC(p('year'), p('month') - 1, p('day'), p('hour'), p('minute'));
  return Math.round((wall - Math.floor(utc / 60000) * 60000) / 60000);
}

/** Wall clock of `z` at `utc` as a UTC-based Date (read it with getUTC*). */
const wall = (z: Zone, utc: number) => new Date(utc + offsetAt(z, utc) * 60000);

const TIME = String.raw`(\d{1,2})(?::(\d{2}))?\s*(am|pm)?`;
const tzRe = new RegExp(`^(?:${TIME}|now|time)(?:\\s+(.+?))?\\s+(?:to|in|into)\\s+(.+)$`, 'i');
const nowRe = /^(?:now|time)\s+(?:in|at)\s+(.+)$/i;

const hhmm = (d: Date) => `${String(d.getUTCHours()).padStart(2, '0')}:${String(d.getUTCMinutes()).padStart(2, '0')}`;
const dayOf = (d: Date) => Date.UTC(d.getUTCFullYear(), d.getUTCMonth(), d.getUTCDate()) / 86400000;

/** A conversion, or why the text reads as a time conversion that has no answer (a wall time the clocks skip). */
function convertTime(q: string, now: number): Conversion | string | null {
  let src: Zone | null, dst: Zone | null;
  let utcs = [now];
  const n = nowRe.exec(q);
  const m = n ? null : tzRe.exec(q);
  if (n) {
    src = zone('local');
    dst = zone(n[1]);
  } else if (m) {
    const [, hs, ms, ap, from, to] = m;
    src = from ? zone(from) : zone('local');
    dst = zone(to);
    if (!src || !dst) return null;
    if (hs !== undefined) {
      if (ms === undefined && !ap) return null; // "10 paris to tokyo" is not a time
      let h = Number(hs);
      const mi = Number(ms ?? 0);
      if (mi > 59 || (ap ? h < 1 || h > 12 : h > 23)) return null;
      if (ap) h = (h % 12) + (ap.toLowerCase() === 'pm' ? 12 : 0);
      // That wall time today in the source zone. Each offset the zone has around that day is tried; an instant counts
      // only if it reads back as that wall time. None: the clocks skip it (spring forward). Two: it happens twice (fall back).
      const today = wall(src, now);
      const w = Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), today.getUTCDate(), h, mi);
      const offs = [...new Set([offsetAt(src, w - 86400000), offsetAt(src, w), offsetAt(src, w + 86400000)])];
      utcs = [...new Set(offs.map((o) => w - o * 60000).filter((u) => wall(src!, u).getTime() === w))].sort((a, b) => a - b);
      const at = `${String(h).padStart(2, '0')}:${String(mi).padStart(2, '0')}`;
      if (!utcs.length) return `${at} doesn't exist in ${src.label} today: the clocks skip it`;
    }
  } else return null;
  if (!src || !dst) return null;
  const times = utcs.map((u) => wall(dst!, u));
  const copy = [...new Set(times.map(hhmm))].join(' or ');
  // The real day delta, from the source's date: UTC-12 -> UTC+14 can be two days on.
  const days = dayOf(times[0]) - dayOf(wall(src, utcs[0]));
  const day = days === 1 ? ' (next day)' : days === -1 ? ' (previous day)' : days ? ` (${days > 0 ? '+' : ''}${days} days)` : '';
  const twice = utcs.length > 1 ? ` (happens twice in ${src.label} today)` : '';
  return { display: `${copy} ${dst.label}${day}${twice}`, copy };
}

/** Parses "10 km to mi", "72f in c", "14:30 paris to tokyo", "now in tokyo". Null when it isn't a conversion. */
export function convert(input: string, now = Date.now()): Conversion | null {
  const r = parse(input, now);
  return typeof r === 'string' ? null : r;
}

/** Why `input`, which reads as a conversion, has no result (e.g. a skipped wall time); null otherwise. */
export function convertProblem(input: string, now = Date.now()): string | null {
  const r = parse(input, now);
  return typeof r === 'string' ? r : null;
}

function parse(input: string, now: number): Conversion | string | null {
  const q = input.trim();
  if (q.length < 4 || q.length > 80) return null;
  return convertUnits(q) ?? convertTime(q, now);
}

// ---------- suggestions (CV-3) ----------

export interface Suggestion {
  kind: 'unit' | 'zone' | 'keyword' | 'template';
  label: string; // shown in the list
  detail: string; // muted, right of the label
  insert: string; // replaces text[from, to)
}
export interface Suggestions {
  from: number;
  to: number;
  partial: string; // what the user typed of the current token (text[from, caret))
  items: Suggestion[];
}

const MAX_ITEMS = 8;
// Built-in "commonly used" weights (unlisted = 0); the user's history adds to them (see usage()).
const commonUnits: Record<string, number> = {
  km: 10, m: 9, mi: 9, cm: 8, ft: 8, in: 7, mm: 6, yd: 4, kg: 9, g: 8, lb: 9, oz: 7, '°C': 10, '°F': 10, K: 4,
  L: 8, ml: 8, gal: 6, cup: 5, 'fl oz': 5, 'km/h': 8, mph: 8, 'm/s': 5, kn: 3, 'm²': 6, 'ft²': 5, ha: 4, acre: 4, 'km²': 4,
  KB: 6, MB: 8, GB: 9, TB: 6, MiB: 5, GiB: 6, mbit: 4, h: 8, min: 8, s: 7, d: 6, wk: 4, yr: 4, ms: 5,
};
const commonZones: Record<string, number> = {
  utc: 10, 'new york': 10, london: 9, paris: 9, tokyo: 9, 'los angeles': 8, berlin: 7, sydney: 7, local: 6, chicago: 6,
  'san francisco': 6, singapore: 6, 'hong kong': 6, dubai: 6, mumbai: 5, shanghai: 5, beijing: 5, toronto: 5, cet: 5, pst: 5, est: 5,
  seoul: 4, 'sao paulo': 4, moscow: 4,
};

interface Cand { names: string[]; key: string; weight: number; detail: (name: string) => string; label: (name: string) => string }

const lower = (s: string) => s.toLowerCase().replace(/\s+/g, ' ');
const unitCand = (u: Unit): Cand => ({
  names: [u.sym, ...u.aliases], key: 'u:' + u.sym, weight: commonUnits[u.sym] ?? 0,
  detail: (n) => (n === u.sym ? '' : `${u.sym} · `) + dimNames[u.dim], label: (n) => n,
});
const zoneLabel = (n: string) => (/^(?:[a-z]{1,3}|[a-z]{2}[sd]t)$/.test(n) && n !== 'rio' ? n.toUpperCase() : n.replace(/\b\w/g, (c) => c.toUpperCase()));
let zoneCands: Cand[] | undefined;
function zoneList(): Cand[] {
  if (!zoneCands) {
    const by = new Map<string, string>([['local', 'this PC'], ['utc', 'UTC']]);
    for (const [a, tz] of Object.entries(zoneAliases)) by.set(a, tz);
    for (const [c, tz] of cities()) if (!by.has(c)) by.set(c, tz);
    zoneCands = [...by].map(([n, tz]) => ({ names: [n], key: 'z:' + n, weight: commonZones[n] ?? 0, detail: () => tz, label: zoneLabel }));
  }
  return zoneCands;
}

/** Candidates whose name starts with `partial`, best first: exact match (2+ chars), then weight + history, then shortest. */
function rank(cands: Cand[], partial: string, freq: Map<string, number>): { name: string; c: Cand }[] {
  const p = lower(partial);
  const out: { name: string; c: Cand; score: number }[] = [];
  for (const c of cands) {
    const name = c.names.filter((n) => lower(n).startsWith(p)).sort((a, b) => (a === c.names[0] ? -1 : b === c.names[0] ? 1 : a.length - b.length))[0];
    if (name === undefined) continue;
    const exact = p.length >= 2 && lower(name) === p;
    out.push({ name, c, score: (exact ? 100 : 0) + c.weight + 4 * Math.min(freq.get(c.key) ?? 0, 10) });
  }
  return out.sort((a, b) => b.score - a.score || a.name.length - b.name.length || a.name.localeCompare(b.name)).slice(0, MAX_ITEMS);
}

/** History -> how often each unit (`u:km`) and zone name (`z:paris`) was used, counting each entry's runs. */
export function usage(history: { expr: string; uses: number }[]): Map<string, number> {
  const f = new Map<string, number>();
  const add = (k: string, n: number) => f.set(k, (f.get(k) ?? 0) + n);
  for (const { expr, uses } of history) {
    const q = expr.trim();
    const m = unitRe.exec(q);
    for (const k of m ? m[2].matchAll(kwRe) : []) {
      const [a, b] = [unit(m![2].slice(0, k.index)), unit(m![2].slice(k.index + k[0].length))];
      if (a && b) {
        add('u:' + a.sym, uses);
        add('u:' + b.sym, uses);
        break;
      }
    }
    const n = nowRe.exec(q);
    const t = n ? [n[1]] : tzRe.exec(q)?.slice(4) ?? [];
    for (const z of t) if (z && zone(z)) add('z:' + lower(z.trim()), uses);
  }
  return f;
}

export const templates: Suggestion[] = [
  { kind: 'template', label: '<n> <unit> to <unit>', detail: 'Units', insert: '<n> <unit> to <unit>' },
  { kind: 'template', label: '<time> <city> to <city>', detail: 'Time zones', insert: '<time> <city> to <city>' },
  { kind: 'template', label: 'now in <city>', detail: 'Current time', insert: 'now in <city>' },
];
const PLACEHOLDER = /<\w+>/g;
const TIME_START = /^(?:\d{1,2}:\d{2}\s*(?:am|pm)?|\d{1,2}\s*(?:am|pm)|now|time)(?=\s)/i;
const NUM_START = new RegExp(`^${NUM}`);
const tzKwRe = /\s+(?:to|in|into)(?=\s)/gi;

/**
 * Suggestions for the token being typed at the caret (`start`) or for the selected `<placeholder>`. Context-aware: after a
 * number any unit, after `to` units of the source's dimension; cities around a time; templates on an empty input.
 * Empty when the input already converts (so Enter copies), or nothing fits.
 */
export function suggest(text: string, start: number, end = start, freq = new Map<string, number>()): Suggestions {
  const sel = text.slice(start, end);
  // A caret inside a word replaces the rest of it too ("10 k|m" -> "10 km"); a selected placeholder is replaced whole.
  const to = sel ? end : end + /^\S*/.exec(text.slice(end))![0].length;
  const none: Suggestions = { from: start, to, partial: '', items: [] };
  if (sel && !/^<\w+>$/.test(sel)) return none;
  const before = text.slice(0, start);
  const after = text.slice(to);
  if (convert(text)) return none; // complete: Enter copies
  const b = before.trimStart();
  const sp = after && /^\s/.test(after) ? '' : ' '; // a source unit or zone gets a space before what comes next
  const out = (partial: string, items: Suggestion[]): Suggestions => ({ from: start - partial.length, to, partial, items });
  const map = (kind: Suggestion['kind'], r: { name: string; c: Cand }[], f: (s: string) => string) =>
    r.map(({ name, c }) => ({ kind, label: f(c.label(name)), detail: c.detail(name), insert: f(c.label(name)) }));
  // "to <x>" items after a complete source ("10 km ", "10 km t", "14:30 paris to").
  const kwItems = (tail: string, kw: string, cands: Cand[], kind: Suggestion['kind']) =>
    out(tail, map(kind, rank(cands, '', freq), (s) => `${kw} ${s}`));

  if (!b) return after.trim() ? none : out('', templates);
  const t = TIME_START.exec(b);
  if (t) {
    const rest = b.slice(t[0].length);
    const kw = /^(?:now|time)$/i.test(t[0]) ? 'in' : 'to';
    for (const k of rest.matchAll(tzKwRe)) {
      const left = rest.slice(0, k.index);
      if (!left.trim() || zone(left)) {
        const partial = rest.slice(k.index + k[0].length).trimStart();
        return out(partial, map('zone', rank(zoneList(), partial, freq), (s) => s));
      }
    }
    const tail = /^(.*\S)\s+(\S*)$/.exec(rest);
    if (tail && zone(tail[1]) && kw.startsWith(tail[2].toLowerCase())) return kwItems(tail[2], kw, zoneList(), 'keyword');
    const partial = rest.trimStart();
    // "now " -> "in <city>"; "14:30 t" -> "to <city>" (an empty source after a time lists source cities).
    if (!tail && (partial || kw === 'in') && kw.startsWith(partial.toLowerCase())) return kwItems(partial, kw, zoneList(), 'keyword');
    return out(partial, map('zone', rank(zoneList(), partial, freq), (s) => s + sp));
  }
  const n = NUM_START.exec(b);
  if (n) {
    const rest = b.slice(n[0].length);
    if (!rest) return none; // still typing the number
    for (const k of rest.matchAll(kwRe)) {
      const src = unit(rest.slice(0, k.index));
      if (src) {
        const partial = rest.slice(k.index + k[0].length).trimStart();
        const same = defined.filter((u) => u.dim === src.dim && u !== src).map(unitCand);
        return out(partial, map('unit', rank(same, partial, freq), (s) => s));
      }
    }
    const tail = /^(.*\S)\s+(\S*)$/.exec(rest);
    const src = tail && unit(tail[1]);
    if (src && 'to'.startsWith(tail[2].toLowerCase())) {
      return kwItems(tail[2], 'to', defined.filter((u) => u.dim === src.dim && u !== src).map(unitCand), 'keyword');
    }
    const partial = rest.trimStart();
    return out(partial, map('unit', rank(defined.map(unitCand), partial, freq), (s) => s + sp));
  }
  // Letters only: the "now in" / "time in" templates.
  if (/^[a-z]+$/i.test(b)) {
    const items = templates.slice(2).concat({ ...templates[2], label: 'time in <city>', insert: 'time in <city>' });
    return out(b, items.filter((i) => i.insert.startsWith(b.toLowerCase())));
  }
  return none;
}

/** The next `<placeholder>` at or after `from` (else the first one), as a selection. */
export function nextPlaceholder(text: string, from: number): { start: number; end: number } | null {
  const all = [...text.matchAll(PLACEHOLDER)];
  const m = all.find((x) => x.index >= from) ?? all[0];
  return m ? { start: m.index, end: m.index + m[0].length } : null;
}

/** Starts like a conversion (a number, a time, or "now"): only then does the flyout search offer conversion suggestions. */
export const looksLikeConversion = (text: string) => /^\s*(?:[+-]?\.?\d|now(?:\s|$))/i.test(text);

/** Inserts a suggestion; the caret goes to the next placeholder (selected) if any, else after the insertion. */
export function applySuggestion(text: string, s: { from: number; to: number }, insert: string): { text: string; start: number; end: number } {
  const t = text.slice(0, s.from) + insert + text.slice(s.to);
  const caret = s.from + insert.length;
  return { text: t, ...(nextPlaceholder(t, s.from) ?? { start: caret, end: caret }) };
}
