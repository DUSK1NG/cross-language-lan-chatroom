import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..', '..');

describe('LChat pure-vector brand assets and multi-platform icons', () => {
  it('ships layered pure-path SVG master icon and wordmark with zero <text> elements', () => {
    const iconSvg = fs.readFileSync(path.join(root, 'assets/brand/lchat-icon.svg'), 'utf8');
    const wordmarkSvg = fs.readFileSync(path.join(root, 'assets/brand/lchat-wordmark.svg'), 'utf8');
    const publicIconSvg = fs.readFileSync(path.join(root, 'frontend/public/lchat-icon.svg'), 'utf8');

    assert.equal(publicIconSvg, iconSvg, 'frontend/public/lchat-icon.svg must match assets/brand/lchat-icon.svg');
    for (const [name, svg] of [['lchat-icon.svg', iconSvg], ['lchat-wordmark.svg', wordmarkSvg]]) {
      assert.doesNotMatch(svg, /<text[\s>]/i, `${name} must not depend on <text> or system fonts`);
      assert.match(svg, /<path\b/, `${name} must contain vector <path> geometry`);
      assert.match(svg, /viewBox="/, `${name} must declare a viewBox`);
    }
    for (const id of ['layer-badge', 'badge-backplate', 'layer-glyph-L', 'layer-chat-spark']) {
      assert.match(iconSvg, new RegExp(`id="${id}"`), `lchat-icon.svg missing layer ${id}`);
    }
    for (const id of ['layer-badge', 'badge-backplate', 'glyph-L', 'layer-chat-spark', 'layer-wordmark-chat', 'glyph-C', 'glyph-h', 'glyph-a', 'glyph-t']) {
      assert.match(wordmarkSvg, new RegExp(`id="${id}"`), `lchat-wordmark.svg missing layer ${id}`);
    }
  });

  it('ships 512x512 desktop PNG and multi-resolution 16..256 Windows ICO', () => {
    const png = fs.readFileSync(path.join(root, 'assets/lan-chat-desktop-icon.png'));
    assert.deepEqual(png.subarray(0, 8), Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]));
    assert.equal(png.readUInt32BE(16), 512, 'desktop icon PNG width must be 512');
    assert.equal(png.readUInt32BE(20), 512, 'desktop icon PNG height must be 512');

    const ico = fs.readFileSync(path.join(root, 'assets/LANChat.ico'));
    assert.equal(ico.readUInt16LE(0), 0);
    assert.equal(ico.readUInt16LE(2), 1);
    const count = ico.readUInt16LE(4);
    const sizes = [];
    for (let i = 0; i < count; i += 1) {
      const off = 6 + i * 16;
      const w = ico[off] || 256;
      const h = ico[off + 1] || 256;
      const dataOffset = ico.readUInt32LE(off + 12);
      assert.equal(w, h, 'ICO entries must be square');
      assert.deepEqual(ico.subarray(dataOffset, dataOffset + 4), Buffer.from([0x89, 0x50, 0x4e, 0x47]));
      sizes.push(w);
    }
    assert.deepEqual(sizes, [16, 32, 48, 64, 128, 256]);
  });

  it('ships Android adaptive icons and wires them in AndroidManifest.xml', () => {
    for (const rel of [
      'android/app/src/main/res/drawable/ic_launcher_background.xml',
      'android/app/src/main/res/drawable/ic_launcher_foreground.xml',
      'android/app/src/main/res/mipmap-anydpi-v26/ic_launcher.xml',
      'android/app/src/main/res/mipmap-anydpi-v26/ic_launcher_round.xml',
      'android/app/src/main/res/drawable/ic_notification.xml'
    ]) {
      assert.ok(fs.existsSync(path.join(root, rel)), `missing ${rel}`);
    }
    const manifest = fs.readFileSync(path.join(root, 'android/app/src/main/AndroidManifest.xml'), 'utf8');
    assert.match(manifest, /android:icon="@mipmap\/ic_launcher"/);
    assert.match(manifest, /android:roundIcon="@mipmap\/ic_launcher_round"/);
  });
});
