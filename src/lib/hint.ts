// Icon hinting for lib/Icon.svelte. Lucide draws on a 24-unit grid with 2-unit strokes, so at 14 CSS px and 125 % or
// 150 % scaling most edges land between device pixels: soft, grey edges. Like font hinting, this moves an icon's points
// onto the device grid for the size it is drawn at: stroke centres on pixel centres for an odd stroke width (on pixel
// edges for an even one), circle radii and rect sizes to whole pixels. Curve control points move with their end points,
// so shapes stay as drawn. Pure (no DOM), tested by scripts/icon-hint.test.mjs.

export type IconNode = [tag: string, attrs: Record<string, string | number>][];

const round3 = (v: number) => Math.round(v * 1000) / 1000;

/** `px`: the icon box in device pixels; `stroke`: the stroke width in whole device pixels. */
export function hint(nodes: IconNode, px: number, stroke: number): IconNode {
  const k = px / 24; // device px per grid unit
  const o = stroke % 2 ? 0.5 : 0;
  const at = (v: number) => round3((Math.round(v * k - o) + o) / k); // a stroke centre
  const len = (v: number) => round3(Math.max(1, Math.round(v * k)) / k); // a size, whole px
  const num = (a: Record<string, string | number>, n: string) => Number(a[n] ?? 0);
  return nodes.map(([tag, a]) => {
    const b = { ...a };
    if (tag === 'path') b.d = path(String(a.d), at);
    else if (tag === 'line') for (const n of ['x1', 'y1', 'x2', 'y2']) b[n] = at(num(a, n));
    else if (tag === 'circle') Object.assign(b, { cx: at(num(a, 'cx')), cy: at(num(a, 'cy')), r: len(num(a, 'r')) });
    else if (tag === 'ellipse') Object.assign(b, { cx: at(num(a, 'cx')), cy: at(num(a, 'cy')), rx: len(num(a, 'rx')), ry: len(num(a, 'ry')) });
    else if (tag === 'rect') Object.assign(b, { x: at(num(a, 'x')), y: at(num(a, 'y')), width: len(num(a, 'width')), height: len(num(a, 'height')) });
    else if (tag === 'polyline' || tag === 'polygon')
      b.points = (String(a.points).match(NUM) ?? []).map((v) => at(Number(v))).join(' ');
    return [tag, b];
  });
}

const NUM = /-?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?/gi;

/** Path data with every on-curve point snapped (`at`), written back in absolute commands. Throws on malformed data. */
export function path(d: string, at: (v: number) => number): string {
  const out: string[] = [];
  let i = 0; // position in d
  let cmd = '';
  // Current point and subpath start, unsnapped (p) and how far snapping moved them (dx, dy).
  let x = 0, y = 0, dx = 0, dy = 0, sx = 0, sy = 0, sdx = 0, sdy = 0;
  const NUM_AT = /[\s,]*(-?(?:\d+\.?\d*|\.\d+)(?:e[-+]?\d+)?)/iy;
  const n = () => {
    NUM_AT.lastIndex = i;
    const m = NUM_AT.exec(d);
    if (!m) throw new Error('bad path');
    i = NUM_AT.lastIndex;
    return Number(m[1]);
  };
  // Arc flags are one character each and may be written without separators ("a2 2 0 0022 17").
  const flag = () => {
    while (/[\s,]/.test(d[i])) i++;
    if (d[i] !== '0' && d[i] !== '1') throw new Error('bad path');
    return Number(d[i++]);
  };
  const pt = (px: number, py: number) => {
    const qx = at(px), qy = at(py);
    [x, y, dx, dy] = [px, py, qx - px, qy - py];
    return `${qx} ${qy}`;
  };
  for (;;) {
    while (/[\s,]/.test(d[i] ?? '')) i++;
    if (i >= d.length) break;
    if (/[a-z]/i.test(d[i])) cmd = d[i++];
    else if (!cmd) throw new Error('bad path');
    const up = cmd.toUpperCase();
    const rel = cmd !== up;
    const [ox, oy] = rel ? [x, y] : [0, 0];
    if (up === 'Z') {
      out.push('Z');
      [x, y, dx, dy] = [sx, sy, sdx, sdy];
      continue;
    }
    if (up === 'M') {
      out.push('M' + pt(ox + n(), oy + n()));
      [sx, sy, sdx, sdy] = [x, y, dx, dy];
      cmd = rel ? 'l' : 'L'; // further pairs are line-tos
    } else if (up === 'L' || up === 'T') out.push(up + pt(ox + n(), oy + n()));
    else if (up === 'H') out.push('L' + pt(ox + n(), y));
    else if (up === 'V') out.push('L' + pt(x, oy + n()));
    else if (up === 'C') {
      const [ax, ay, bx, by] = [ox + n(), oy + n(), ox + n(), oy + n()];
      const c1 = `${round3(ax + dx)} ${round3(ay + dy)}`;
      const end = pt(ox + n(), oy + n());
      out.push(`C${c1} ${round3(bx + dx)} ${round3(by + dy)} ${end}`);
    } else if (up === 'S' || up === 'Q') {
      const [bx, by] = [ox + n(), oy + n()];
      const [pdx, pdy] = [dx, dy];
      const end = pt(ox + n(), oy + n());
      // S: the control point belongs to the end; Q: shared, so it moves by the average.
      const [mx, my] = up === 'S' ? [dx, dy] : [(pdx + dx) / 2, (pdy + dy) / 2];
      out.push(`${up}${round3(bx + mx)} ${round3(by + my)} ${end}`);
    } else if (up === 'A') {
      const [rx, ry, rot, large, sweep] = [n(), n(), n(), flag(), flag()];
      out.push(`A${rx} ${ry} ${rot} ${large} ${sweep} ${pt(ox + n(), oy + n())}`);
    }
  }
  return out.join('');
}
