import { randomUUID } from 'node:crypto';

const DEFAULT_MAX_TURNS = 24;
const DEFAULT_MAX_RETRIES = 2;

/**
 * Isolated per-conversation context store (`dm:<user_code>` or `group:<group_id>`).
 * Guarantees zero cross-conversation context leakage across DMs and groups.
 */
export class ConversationContextStore {
  constructor(maxTurns = DEFAULT_MAX_TURNS) {
    this.maxTurns = maxTurns;
    this.sessions = new Map();
  }

  static keyFor(event) {
    const data = event?.data ?? {};
    if (data.group_id) return `group:${String(data.group_id).trim()}`;
    return `dm:${String(data.sender_code ?? 'unknown').trim().toLowerCase()}`;
  }

  getHistory(sessionKey) {
    return [...(this.sessions.get(sessionKey) ?? [])];
  }

  append(sessionKey, role, content) {
    const list = this.sessions.get(sessionKey) ?? [];
    list.push({ role, content, timestamp: new Date().toISOString() });
    if (list.length > this.maxTurns * 2) {
      list.splice(0, list.length - this.maxTurns * 2);
    }
    this.sessions.set(sessionKey, list);
  }

  reset(sessionKey) {
    this.sessions.delete(sessionKey);
  }

  turnCount(sessionKey) {
    return Math.ceil((this.sessions.get(sessionKey)?.length ?? 0) / 2);
  }
}

/**
 * Resolves credentials via the DSH credential manager first, with optional env fallback.
 * Never logs or prints secret token contents.
 */
export async function resolveCredentials(options = {}) {
  const manager = options.credentials;
  const readSecret = async (name, envName) => {
    if (manager && typeof manager.get === 'function') {
      const value = await manager.get(name);
      if (typeof value === 'string' && value.trim()) return value.trim();
    }
    const envValue = options.env?.[envName] ?? process.env[envName];
    return typeof envValue === 'string' ? envValue.trim() : '';
  };

  const apiUrl = (await readSecret('lanchat.api_url', 'LANCHAT_BOT_URL')).replace(/\/+$/, '');
  const botToken = await readSecret('lanchat.bot_token', 'LANCHAT_BOT_TOKEN');
  if (!apiUrl || !botToken) {
    return null;
  }
  return { apiUrl, botToken };
}

/**
 * HTTP client for `/bot/v1/*` honoring `request_id` idempotency and `429 Retry-After`.
 */
export class BotApiClient {
  constructor({ apiUrl, botToken, fetchImpl = globalThis.fetch, sleepImpl = defaultSleep }) {
    this.apiUrl = apiUrl.replace(/\/+$/, '');
    this.botToken = botToken;
    this.fetchImpl = fetchImpl;
    this.sleepImpl = sleepImpl;
  }

  async request(method, path, body, { requestId, maxRetries = DEFAULT_MAX_RETRIES } = {}) {
    const headers = {
      Authorization: `Bearer ${this.botToken}`,
      'Content-Type': 'application/json'
    };
    if (requestId) headers['X-Request-Id'] = requestId;

    for (let attempt = 0; attempt <= maxRetries; attempt += 1) {
      const res = await this.fetchImpl(`${this.apiUrl}${path}`, {
        method,
        headers,
        body: body !== undefined ? JSON.stringify(body) : undefined
      });
      if (res.status === 429 && attempt < maxRetries) {
        const retryAfter = Number.parseInt(res.headers.get('retry-after') ?? '1', 10);
        await this.sleepImpl(Math.max(1, Number.isFinite(retryAfter) ? retryAfter : 1) * 1000);
        continue;
      }
      const data = await res.json().catch(() => ({}));
      if (!res.ok) {
        const err = new Error(data.message || `Bot API ${method} ${path} failed (${res.status})`);
        err.status = res.status;
        err.code = data.error;
        throw err;
      }
      return data;
    }
    throw new Error(`Bot API ${method} ${path} exceeded retry limit`);
  }

  postMessage(payload, requestId = randomUUID()) {
    return this.request('POST', '/bot/v1/messages', { ...payload, request_id: requestId }, { requestId });
  }

  patchMessage(messageId, payload) {
    return this.request('PATCH', `/bot/v1/messages/${encodeURIComponent(messageId)}`, payload);
  }

  stopMessage(messageId) {
    return this.request('POST', `/bot/v1/messages/${encodeURIComponent(messageId)}/stop`, {});
  }

  setThinking(payload) {
    return this.request('POST', '/bot/v1/thinking', payload);
  }
}

function defaultSleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

/**
 * Creates a lightweight DSH plugin instance.
 * - Silently hibernates when credentials are missing (never crashes the host).
 * - Isolates context per conversation (`dm:<code_lower>` / `group:<id>`).
 * - Handles `/new`, `/reset`, `/status`, `/cancel`, `/bot-ping` and streaming replies.
 */
export async function createDshLanChatPlugin(options = {}) {
  const logger = options.logger ?? { info() {}, warn() {}, error() {} };
  const creds = await resolveCredentials(options);
  if (!creds) {
    logger.info('dsh-lanchat: credentials not configured; hibernating silently.');
    return {
      active: false,
      hibernating: true,
      async start() {
        return { status: 'hibernating' };
      },
      async stop() {},
      async handleEvent() {
        return { handled: false, reason: 'hibernating' };
      }
    };
  }

  const client = options.client ?? new BotApiClient({
    apiUrl: creds.apiUrl,
    botToken: creds.botToken,
    fetchImpl: options.fetchImpl,
    sleepImpl: options.sleepImpl
  });
  const contexts = new ConversationContextStore(options.maxTurns ?? DEFAULT_MAX_TURNS);
  const inflight = new Map(); // sessionKey -> { abortController, messageId }
  const responder = options.onGenerate ?? (async ({ prompt }) => ({ content: `已收到：${prompt}` }));
  let socket = null;
  let stopped = false;

  const targetPayload = (event) => {
    const data = event?.data ?? {};
    if (data.group_id) return { group_id: data.group_id };
    return { target_user_code: data.sender_code };
  };

  async function handleEvent(event) {
    const kind = event?.event;
    const data = event?.data ?? {};
    const sessionKey = ConversationContextStore.keyFor(event);

    if (kind === 'stream.cancel') {
      for (const [key, active] of inflight.entries()) {
        if (active.messageId === data.message_id) {
          active.abortController.abort();
          inflight.delete(key);
        }
      }
      return { handled: true, action: 'stream.cancelled' };
    }

    if (kind === 'confirm.responded') {
      if (typeof options.onConfirmResponded === 'function') {
        await options.onConfirmResponded(data);
      }
      return { handled: true, action: 'confirm.responded' };
    }

    if (kind === 'persona.updated') {
      return { handled: true, action: 'persona.updated' };
    }

    if (kind === 'command.slash') {
      const cmd = String(data.slash_command ?? '').toLowerCase();
      const target = targetPayload(event);
      if (cmd === '/new' || cmd === '/reset') {
        contexts.reset(sessionKey);
        await client.postMessage({
          ...target,
          content: '已开启新对话，当前会话上下文已清空。',
          ...(data.group_id ? { ephemeral: true, visible_to_user_code: data.sender_code } : {})
        });
        return { handled: true, action: 'context.reset' };
      }
      if (cmd === '/bot-ping') {
        await client.postMessage({
          ...target,
          content: 'pong（DSH 机器人在线）',
          ...(data.group_id ? { ephemeral: true, visible_to_user_code: data.sender_code } : {})
        });
        return { handled: true, action: 'ping' };
      }
      if (cmd === '/status') {
        const turns = contexts.turnCount(sessionKey);
        await client.postMessage({
          ...target,
          content: `当前会话已记录 ${turns} 轮上下文，状态正常。`,
          ...(data.group_id ? { ephemeral: true, visible_to_user_code: data.sender_code } : {})
        });
        return { handled: true, action: 'status' };
      }
      if (cmd === '/cancel') {
        const active = inflight.get(sessionKey);
        if (active) {
          active.abortController.abort();
          inflight.delete(sessionKey);
          if (active.messageId) {
            await client.stopMessage(active.messageId).catch(() => undefined);
          }
        }
        return { handled: true, action: 'cancel' };
      }
    }

    if (kind !== 'message.dm' && kind !== 'message.group_mention') {
      return { handled: false };
    }

    const prompt = String(data.content ?? '').trim();
    if (!prompt && !data.media) return { handled: false };

    contexts.append(sessionKey, 'user', prompt || '[媒体消息]');
    const target = targetPayload(event);
    const abortController = new AbortController();
    const state = { abortController, messageId: '' };
    inflight.set(sessionKey, state);

    try {
      await client.setThinking({ ...target, active: true, label: '正在思考…' }).catch(() => undefined);
      const started = await client.postMessage({
        ...target,
        content: '',
        streaming: true,
        reply_to_message_id: data.message_id || ''
      });
      state.messageId = started.message_id;

      const result = await responder({
        sessionKey,
        prompt,
        history: contexts.getHistory(sessionKey),
        media: data.media ?? null,
        signal: abortController.signal,
        onChunk: async ({ content, reasoning }) => {
          if (abortController.signal.aborted) return;
          await client.patchMessage(state.messageId, {
            ...(content !== undefined ? { content, append: true } : {}),
            ...(reasoning !== undefined ? { reasoning_content: reasoning, append_reasoning: true } : {}),
            done: false
          });
        }
      });

      if (!abortController.signal.aborted) {
        const finalText = String(result?.content ?? '');
        await client.patchMessage(state.messageId, {
          content: finalText,
          ...(result?.reasoning ? { reasoning_content: String(result.reasoning) } : {}),
          done: true
        });
        contexts.append(sessionKey, 'assistant', finalText);
      }
      return { handled: true, messageId: state.messageId };
    } finally {
      inflight.delete(sessionKey);
      await client.setThinking({ ...target, active: false }).catch(() => undefined);
    }
  }

  return {
    active: true,
    hibernating: false,
    contexts,
    client,
    handleEvent,
    async start() {
      const wsUrl = creds.apiUrl.replace(/^http/i, 'ws') + '/bot/v1/ws';
      const WebSocketCtor = options.WebSocketImpl ?? globalThis.WebSocket;
      if (!WebSocketCtor) {
        throw new Error('dsh-lanchat requires Node.js >= 22 WebSocket support');
      }
      stopped = false;
      socket = new WebSocketCtor(wsUrl, {
        headers: { Authorization: `Bearer ${creds.botToken}` }
      });
      socket.addEventListener('message', (msg) => {
        try {
          const event = JSON.parse(String(msg.data));
          void handleEvent(event).catch((err) => logger.error('dsh-lanchat event error', err?.message));
        } catch {
          // Ignore malformed frame.
        }
      });
      return { status: 'connecting', wsUrl };
    },
    async stop() {
      stopped = true;
      for (const active of inflight.values()) active.abortController.abort();
      inflight.clear();
      if (socket && !stopped) socket.close();
      if (socket) {
        try { socket.close(); } catch { /* ignore */ }
        socket = null;
      }
    }
  };
}
