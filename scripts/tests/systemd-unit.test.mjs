import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { describe, it } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');

describe('systemd service template and renderer', () => {
  it('uses the real lan-chat-server binary, LF endings, LoadCredential, and avoids DynamicUser ReadWritePaths conflict', () => {
    const raw = fs.readFileSync(path.join(root, 'deploy/systemd/lan-chat-online.service'), 'utf8');
    assert.ok(!raw.includes('\r'), 'systemd unit must use LF line endings');
    assert.match(raw, /ExecStart=\/usr\/local\/bin\/lan-chat-server\b/);
    assert.ok(!raw.includes('/usr/local/bin/lan-chat-online'), 'must not reference nonexistent lan-chat-online binary');
    assert.match(raw, /^DynamicUser=yes$/m);
    assert.match(raw, /^StateDirectory=lan-chat-online$/m);
    assert.match(raw, /^LoadCredential=tls-cert:/m);
    assert.match(raw, /^LoadCredential=tls-key:/m);
    assert.ok(
      !/^ReadWritePaths=\/var\/lib\/lan-chat-online$/m.test(raw),
      'DynamicUser=yes with StateDirectory=lan-chat-online must not duplicate ReadWritePaths=/var/lib/lan-chat-online',
    );
  });

  it('render-systemd-unit.sh uses LF endings, implements --state-directory, and gates StateDirectory to /var/lib', () => {
    const raw = fs.readFileSync(path.join(root, 'scripts/render-systemd-unit.sh'), 'utf8');
    assert.ok(!raw.includes('\r'), 'shell script must use LF line endings');
    assert.match(raw, /--state-directory\)/, 'advertised --state-directory flag must be parsed');
    assert.match(raw, /\/var\/lib\//, 'renderer must distinguish /var/lib StateDirectory from custom paths');
  });
});
