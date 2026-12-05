# dsh-lanchat（大肥鱼轻量接入模板）

面向 DSH（大肥鱼）的零外部依赖参考插件模板，用于接入 LetsChat / LAN Chat 开放 Bot 接口（`/bot/v1/ws` + `/bot/v1/*`）。

## 特性

- **未填凭据静默休眠**：未配置 `lanchat.api_url` 或 `lanchat.bot_token` 时直接进入休眠，不报错、不阻塞宿主启动。
- **凭据走 DSH 凭证管理**：优先调用宿主传入的 `credentials.get('lanchat.api_url')` / `credentials.get('lanchat.bot_token')`，仅在本地调试时回退环境变量 `LANCHAT_BOT_URL` / `LANCHAT_BOT_TOKEN`，绝不落盘明文密钥。
- **每会话独立上下文**：严格按 `dm:<user_code>` 与 `group:<group_id>` 隔离历史上下文，支持 `/new`、`/reset`、`/status`、`/cancel`、`/bot-ping` 斜杠指令。
- **完整支持流式与限流退避**：支持 `POST /bot/v1/messages`（带 `request_id` 幂等与 `streaming: true`）+ `PATCH` 流式增量与折叠思考过程，自动遵守 `429 Retry-After`。

## 快速使用

```js
import { createDshLanChatPlugin } from './index.mjs';

const plugin = await createDshLanChatPlugin({
  credentials: dshCredentialManager,
  async onGenerate({ prompt, history, onChunk }) {
    await onChunk({ reasoning: '分析请求意图…' });
    return { content: `回答：${prompt}` };
  }
});

await plugin.start();
```

## 运行单测

```bash
node --test test/*.test.mjs
```
