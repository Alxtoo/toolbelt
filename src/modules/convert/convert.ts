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
  const alias = zoneAliases[s];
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

function convertTime(q: string, now: number): Conversion | null {
  let src: Zone | null, dst: Zone | null;
  let utc = now;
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
      // That wall time today in the source zone; refine the offset once for DST.
      const today = wall(src, now);
      const w = Date.UTC(today.getUTCFullYear(), today.getUTCMonth(), today.getUTCDate(), h, mi);
      utc = w - offsetAt(src, w - offsetAt(src, w) * 60000) * 60000;
    }
  } else return null;
  if (!src || !dst) return null;
  const [a, b] = [wall(src, utc), wall(dst, utc)];
  const hhmm = `${String(b.getUTCHours()).padStart(2, '0')}:${String(b.getUTCMinutes()).padStart(2, '0')}`;
  const days = Math.round((Date.UTC(b.getUTCFullYear(), b.getUTCMonth(), b.getUTCDate()) - Date.UTC(a.getUTCFullYear(), a.getUTCMonth(), a.getUTCDate())) / 86400000);
  const day = days > 0 ? ' (next day)' : days < 0 ? ' (previous day)' : '';
  return { display: `${hhmm} ${dst.label}${day}`, copy: hhmm };
}

/** Parses "10 km to mi", "72f in c", "14:30 paris to tokyo", "now in tokyo". Null when it isn't a conversion. */
export function convert(input: string, now = Date.now()): Conversion | null {
  const q = input.trim();
  if (q.length < 4 || q.length > 80) return null;
  return convertUnits(q) ?? convertTime(q, now);
}
