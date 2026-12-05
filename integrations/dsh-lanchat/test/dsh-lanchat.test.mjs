import assert from 'node:assert/strict';
import test from 'node:test';

import { BotApiClient, ConversationContextStore, createDshLanChatPlugin } from '../index.mjs';

test('silently hibernates when credentials are missing without throwing', async () => {
  const logs = [];
  const plugin = await createDshLanChatPlugin({
    credentials: { get: async () => '' },
    env: {},
    logger: { info: (m) => logs.push(m), warn() {}, error() {} }
  });
  assert.equal(plugin.active, false);
  assert.equal(plugin.hibernating, true);
  assert.deepEqual(await plugin.start(), { status: 'hibernating' });
  assert.deepEqual(await plugin.handleEvent({ event: 'message.dm', data: { content: 'hi' } }), {
    handled: false,
    reason: 'hibernating'
  });
  assert.ok(logs.some((line) => line.includes('hibernating')));
});

test('isolates conversation contexts per DM and group and handles slash commands & streaming', async () => {
  const calls = [];
  const fakeFetch = async (url, init) => {
    const body = init.body ? JSON.parse(init.body) : null;
    calls.push({ method: init.method, url, headers: init.headers, body });
    return {
      ok: true,
      status: 200,
      headers: new Headers(),
      async json() {
        return { message_id: `msg-${calls.length}` };
      }
    };
  };

  const plugin = await createDshLanChatPlugin({
    credentials: {
      async get(key) {
        if (key === 'lanchat.api_url') return 'https://chat.example.com:8444';
        if (key === 'lanchat.bot_token') return 'lcb_test_token_1234567890';
        return '';
      }
    },
    fetchImpl: fakeFetch,
    async onGenerate({ prompt, history, onChunk }) {
      await onChunk({ reasoning: '正在检查上下文' });
      return { content: `回复(${history.length}): ${prompt}` };
    }
  });

  assert.equal(plugin.active, true);
  assert.equal(plugin.hibernating, false);

  // DM from Alice vs Group g-1 must keep strictly separate histories.
  await plugin.handleEvent({
    event: 'message.dm',
    data: { message_id: 'u-1', sender_code: 'a001', content: '你好' }
  });
  await plugin.handleEvent({
    event: 'message.group_mention',
    data: { message_id: 'u-2', group_id: 'g-1', sender_code: 'b002', content: '@大肥鱼 汇报进度' }
  });

  assert.equal(plugin.contexts.turnCount('dm:a001'), 1);
  assert.equal(plugin.contexts.turnCount('group:g-1'), 1);
  assert.equal(plugin.contexts.getHistory('dm:a001')[0].content, '你好');
  assert.equal(plugin.contexts.getHistory('group:g-1')[0].content, '@大肥鱼 汇报进度');

  // Verify streaming POST carried request_id and Bearer token, followed by PATCH reasoning & done.
  const postCalls = calls.filter((c) => c.method === 'POST' && c.url.endsWith('/bot/v1/messages'));
  assert.ok(postCalls.length >= 2);
  assert.equal(postCalls[0].headers.Authorization, 'Bearer lcb_test_token_1234567890');
  assert.ok(postCalls[0].headers['X-Request-Id']);
  const patchCalls = calls.filter((c) => c.method === 'PATCH');
  assert.ok(patchCalls.some((c) => c.body.reasoning_content === '正在检查上下文'));
  assert.ok(patchCalls.some((c) => c.body.done === true));

  // `/reset` in group clears ONLY `group:g-1`, leaving `dm:a001` untouched, and replies ephemerally!
  await plugin.handleEvent({
    event: 'command.slash',
    data: { group_id: 'g-1', sender_code: 'b002', slash_command: '/reset' }
  });
  assert.equal(plugin.contexts.turnCount('group:g-1'), 0);
  assert.equal(plugin.contexts.turnCount('dm:a001'), 1);
  const lastPost = calls.filter((c) => c.url.endsWith('/bot/v1/messages')).at(-1);
  assert.equal(lastPost.body.ephemeral, true);
  assert.equal(lastPost.body.visible_to_user_code, 'b002');

  // `/bot-ping` responds immediately.
  await plugin.handleEvent({
    event: 'command.slash',
    data: { sender_code: 'a001', slash_command: '/bot-ping' }
  });
  assert.match(calls.filter((c) => c.url.endsWith('/bot/v1/messages')).at(-1).body.content, /pong/i);
});

test('BotApiClient honors HTTP 429 Retry-After before retrying', async () => {
  let attempts = 0;
  const slept = [];
  const client = new BotApiClient({
    apiUrl: 'https://chat.example.com:8444',
    botToken: 'lcb_token_retry_test',
    sleepImpl: async (ms) => { slept.push(ms); },
    fetchImpl: async () => {
      attempts += 1;
      if (attempts === 1) {
        return {
          ok: false,
          status: 429,
          headers: new Headers({ 'Retry-After': '2' }),
          async json() { return { error: 'rate_limited', message: 'slow down' }; }
        };
      }
      return {
        ok: true,
        status: 200,
        headers: new Headers(),
        async json() { return { message_id: 'ok-after-retry' }; }
      };
    }
  });

  const res = await client.postMessage({ target_user_code: 'a001', content: 'hi' }, 'req-1');
  assert.equal(attempts, 2);
  assert.deepEqual(slept, [2000]);
  assert.equal(res.message_id, 'ok-after-retry');
  assert.equal(ConversationContextStore.keyFor({ data: { sender_code: 'A001' } }), 'dm:a001');
});
