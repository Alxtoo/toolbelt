// node --test scripts/ : the color editor's hex/rgb/hsl conversions (src/modules/colors/color.ts).
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { cssRgb, hexToRgb, hslToRgb, rgbToHex, rgbToHsl } from '../src/modules/colors/color.ts';

const round = ({ h, s, l }) => [Math.round(h), Math.round(s), Math.round(l)];

test('hex <-> rgb', () => {
  assert.deepEqual(hexToRgb('#1A2B3C'), { r: 26, g: 43, b: 60 });
  assert.deepEqual(hexToRgb('3ccf8e'), { r: 60, g: 207, b: 142 });
  assert.deepEqual(hexToRgb(' #fff '), { r: 255, g: 255, b: 255 });
  for (const bad of ['', '#12345', '#1234567', '#GGGGGG', 'red', '#12 456']) assert.equal(hexToRgb(bad), null, bad);
  assert.equal(rgbToHex({ r: 26, g: 43, b: 60 }), '#1A2B3C');
  assert.equal(rgbToHex({ r: -5, g: 300, b: 127.6 }), '#00FF80', 'clamped and rounded');
  assert.equal(cssRgb({ r: 26, g: 43, b: 60 }), 'rgb(26, 43, 60)');
});

test('rgb <-> hsl, known values', () => {
  assert.deepEqual(round(rgbToHsl({ r: 255, g: 0, b: 0 })), [0, 100, 50]);
  assert.deepEqual(round(rgbToHsl({ r: 0, g: 255, b: 0 })), [120, 100, 50]);
  assert.deepEqual(round(rgbToHsl({ r: 0, g: 0, b: 255 })), [240, 100, 50]);
  assert.deepEqual(round(rgbToHsl({ r: 255, g: 0, b: 255 })), [300, 100, 50]);
  assert.deepEqual(round(rgbToHsl({ r: 128, g: 128, b: 128 })), [0, 0, 50]);
  assert.deepEqual(round(rgbToHsl({ r: 60, g: 207, b: 142 })), [153, 60, 52]);
  assert.deepEqual(hslToRgb({ h: 0, s: 100, l: 50 }), { r: 255, g: 0, b: 0 });
  assert.deepEqual(hslToRgb({ h: 360, s: 100, l: 50 }), { r: 255, g: 0, b: 0 }, 'hue wraps');
  assert.deepEqual(hslToRgb({ h: 210, s: 0, l: 100 }), { r: 255, g: 255, b: 255 });
  assert.deepEqual(hslToRgb({ h: 0, s: 0, l: 0 }), { r: 0, g: 0, b: 0 });
});

test('round trip is exact: hex -> rgb -> hsl -> rgb -> hex', () => {
  for (let r = 0; r < 256; r += 15) {
    for (let g = 0; g < 256; g += 17) {
      for (let b = 0; b < 256; b += 13) {
        const hex = rgbToHex({ r, g, b });
        assert.equal(rgbToHex(hslToRgb(rgbToHsl(hexToRgb(hex)))), hex, hex);
      }
    }
  }
});
