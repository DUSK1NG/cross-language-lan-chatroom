import { useEffect, useId, useRef, useState } from 'react';
import { Bot, Copy, KeyRound, Plus, RefreshCw, Trash2 } from 'lucide-react';

import { createCommand } from '../bridge/chatBridge';
import type { AccountBot, AccountBotWithToken, BridgeState, ChatBridgeClient, CommandResult } from '../bridge/types';
import { Button } from '../components/ui/button';
import { Switch } from '../components/ui/controls';
import { toast } from '../components/ui/toast';
import { inputClass } from './BotSettingsSection';

const BOT_TYPE_LABELS: Record<string, string> = {
  dsh: 'DSH 大肥鱼',
  astrbot: 'AstrBot',
  open: '通用开放 Bot'
};

type FormState = {
  editingBotId: string | null;
  botType: 'dsh' | 'astrbot' | 'open';
  displayName: string;
  avatar: string;
  visibilityScope: 'self_dm' | 'selected_groups';
  allowedGroupIds: string[];
  triggerMode: 'mention' | 'all';
  basicChat: boolean;
  richMedia: boolean;
  roomActions: boolean;
  enabled: boolean;
};

const emptyForm: FormState = {
  editingBotId: null,
  botType: 'open',
  displayName: '',
  avatar: '🤖',
  visibilityScope: 'self_dm',
  allowedGroupIds: [],
  triggerMode: 'mention',
  basicChat: true,
  richMedia: false,
  roomActions: false,
  enabled: true
};

/** Per-account multi-type Bot manager (DSH / AstrBot / Open Bot) with layered permissions & token reveal. */
export function MultiBotSection({ bridge, state }: { bridge: ChatBridgeClient; state: BridgeState }) {
  const fieldId = useId();
  const [bots, setBots] = useState<AccountBot[]>([]);
  const [form, setForm] = useState<FormState>(emptyForm);
  const [showForm, setShowForm] = useState(false);
  const [revealedToken, setRevealedToken] = useState<AccountBotWithToken | null>(null);
  const [confirmDeleteId, setConfirmDeleteId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState('');
  const pending = useRef<{ id: string; accept(data: NonNullable<CommandResult['botPlatform']>): void } | undefined>(undefined);

  useEffect(() => {
    const unsubscribe = bridge.subscribeCommandResult((result) => {
      const request = pending.current;
      if (!request || result.id !== request.id) return;
      pending.current = undefined;
      setBusy(false);
      if (!result.ok || !result.botPlatform) {
        setStatus(result.error?.message ?? '机器人操作失败');
        return;
      }
      request.accept(result.botPlatform);
    });
    if (state.botPlatform) {
      const command = createCommand('bot.list', {});
      pending.current = {
        id: command.id,
        accept: (data) => {
          setBots(data.bots ?? []);
          setStatus('');
        }
      };
      setBusy(true);
      bridge.dispatch(command);
    }
    return unsubscribe;
  }, [bridge, state.botPlatform]);

  const run = (type: string, payload: Record<string, unknown>, working: string,
    accept: (data: NonNullable<CommandResult['botPlatform']>) => void) => {
    const command = createCommand(type, payload);
    pending.current = { id: command.id, accept };
    setBusy(true);
    setStatus(working);
    bridge.dispatch(command);
  };

  const refresh = () => run('bot.list', {}, '正在读取机器人列表…', (data) => {
    setBots(data.bots ?? []);
    setStatus('');
  });

  const openCreate = () => {
    setForm(emptyForm);
    setShowForm(true);
    setConfirmDeleteId(null);
  };

  const openEdit = (bot: AccountBot) => {
    setForm({
      editingBotId: bot.bot_id,
      botType: (bot.bot_type === 'dsh' || bot.bot_type === 'astrbot' ? bot.bot_type : 'open'),
      displayName: bot.display_name,
      avatar: bot.avatar,
      visibilityScope: bot.visibility_scope === 'selected_groups' ? 'selected_groups' : 'self_dm',
      allowedGroupIds: [...bot.allowed_group_ids],
      triggerMode: bot.trigger_mode === 'all' ? 'all' : 'mention',
      basicChat: bot.permissions.basic_chat,
      richMedia: bot.permissions.rich_media,
      roomActions: bot.permissions.room_actions,
      enabled: bot.enabled
    });
    setShowForm(true);
    setConfirmDeleteId(null);
  };

  const submitForm = () => {
    if (!form.displayName.trim()) {
      setStatus('请输入机器人昵称');
      return;
    }
    const permissions = {
      basic_chat: form.basicChat,
      rich_media: form.richMedia,
      room_actions: form.roomActions
    };
    if (form.editingBotId) {
      const content = JSON.stringify({
        bot_id: form.editingBotId,
        display_name: form.displayName.trim(),
        avatar: form.avatar.trim(),
        visibility_scope: form.visibilityScope,
        allowed_group_ids: form.visibilityScope === 'selected_groups' ? form.allowedGroupIds : [],
        trigger_mode: form.triggerMode,
        permissions,
        enabled: form.enabled
      });
      run('bot.update', { content }, '正在保存机器人配置…', (data) => {
        if (data.bot) {
          setBots((prev) => prev.map((item) => (item.bot_id === data.bot!.bot_id ? data.bot! : item)));
        }
        setShowForm(false);
        setStatus('已保存机器人配置');
      });
    } else {
      const content = JSON.stringify({
        bot_type: form.botType,
        display_name: form.displayName.trim(),
        avatar: form.avatar.trim(),
        visibility_scope: form.visibilityScope,
        allowed_group_ids: form.visibilityScope === 'selected_groups' ? form.allowedGroupIds : [],
        trigger_mode: form.triggerMode,
        permissions
      });
      run('bot.create', { content }, '正在创建机器人…', (data) => {
        if (data.created) {
          setBots((prev) => [data.created!.bot, ...prev]);
          setRevealedToken(data.created);
        }
        setShowForm(false);
        setStatus('已创建机器人，请妥善保存一次性令牌');
      });
    }
  };

  const rotateToken = (botId: string) => {
    run('bot.rotateToken', { content: JSON.stringify({ bot_id: botId }) }, '正在轮换令牌…', (data) => {
      if (data.created) {
        setRevealedToken(data.created);
        setStatus('令牌已轮换，旧令牌已立即失效');
      }
    });
  };

  const deleteBot = (botId: string) => {
    run('bot.delete', { content: JSON.stringify({ bot_id: botId }) }, '正在删除机器人…', () => {
      setBots((prev) => prev.filter((item) => item.bot_id !== botId));
      if (revealedToken?.bot.bot_id === botId) setRevealedToken(null);
      setConfirmDeleteId(null);
      setStatus('已删除机器人');
    });
  };

  const toggleGroup = (groupId: string) => {
    setForm((prev) => ({
      ...prev,
      allowedGroupIds: prev.allowedGroupIds.includes(groupId)
        ? prev.allowedGroupIds.filter((id) => id !== groupId)
        : [...prev.allowedGroupIds, groupId]
    }));
  };

  if (!state.botPlatform) {
    return null;
  }

  return (
    <section aria-labelledby={`${fieldId}-heading`} className="flex flex-col gap-3 rounded-[10px] border border-divider bg-sidebar p-4">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div>
          <h3 id={`${fieldId}-heading`} className="flex items-center gap-1.5 font-semibold text-ink">
            <Bot size={18} aria-hidden="true" />我的账号机器人
          </h3>
          <p className="text-small text-ink-2">每个账号可独立创建多个 DSH 大肥鱼 / AstrBot / 通用开放 Bot，独立分配令牌、可见范围与分层权限。AI 对话默认不启用端到端加密。</p>
        </div>
        <div className="flex items-center gap-2">
          <Button disabled={busy} onClick={refresh}><RefreshCw size={14} aria-hidden="true" />刷新</Button>
          <Button variant="primary" disabled={busy} onClick={openCreate}><Plus size={14} aria-hidden="true" />新建机器人</Button>
        </div>
      </div>

      {revealedToken && (
        <div data-testid="bot-token-reveal" className="rounded-md border border-accent bg-accent-soft p-3 text-small">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <strong className="text-ink">一次性机器人令牌（{revealedToken.bot.display_name} · #{revealedToken.bot.bot_id}）</strong>
            <Button onClick={() => {
              bridge.dispatch(createCommand('message.copy', { text: revealedToken.bot_token }));
              toast.success('已复制机器人令牌');
            }}><Copy size={14} aria-hidden="true" />复制令牌</Button>
          </div>
          <code className="mt-1.5 block break-all rounded-sm bg-surface px-2 py-1 text-small text-ink">{revealedToken.bot_token}</code>
          <p className="mt-1 text-ink-2">服务端仅保存令牌哈希，关闭此提示后将无法再次查看明文；如泄露请立即轮换令牌。</p>
        </div>
      )}

      {showForm && (
        <form className="grid gap-3 rounded-md border border-divider bg-surface p-3.5"
          onSubmit={(event) => { event.preventDefault(); if (!busy) submitForm(); }}>
          <h4 className="font-medium text-ink">{form.editingBotId ? `编辑机器人（#${form.editingBotId}）` : '新建独立机器人'}</h4>
          {!form.editingBotId && (
            <label htmlFor={`${fieldId}-type`} className="grid gap-1 text-body">机器人类型
              <select id={`${fieldId}-type`} value={form.botType} disabled={busy}
                onChange={(event) => setForm((prev) => ({ ...prev, botType: event.target.value as FormState['botType'] }))}
                className={inputClass}>
                <option value="dsh">DSH 大肥鱼</option>
                <option value="astrbot">AstrBot</option>
                <option value="open">通用开放 Bot</option>
              </select>
            </label>
          )}
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-3">
            <label htmlFor={`${fieldId}-name`} className="grid gap-1 text-body sm:col-span-2">机器人昵称
              <input id={`${fieldId}-name`} className={inputClass} maxLength={32} value={form.displayName} disabled={busy}
                placeholder="例如：大肥鱼研发助手"
                onChange={(event) => setForm((prev) => ({ ...prev, displayName: event.target.value }))} />
            </label>
            <label htmlFor={`${fieldId}-avatar`} className="grid gap-1 text-body">头像标记
              <input id={`${fieldId}-avatar`} className={inputClass} maxLength={16} value={form.avatar} disabled={busy}
                placeholder="🤖"
                onChange={(event) => setForm((prev) => ({ ...prev, avatar: event.target.value }))} />
            </label>
          </div>
          <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
            <label htmlFor={`${fieldId}-scope`} className="grid gap-1 text-body">可见范围
              <select id={`${fieldId}-scope`} value={form.visibilityScope} disabled={busy}
                onChange={(event) => setForm((prev) => ({ ...prev, visibilityScope: event.target.value as FormState['visibilityScope'] }))}
                className={inputClass}>
                <option value="self_dm">仅自己私聊</option>
                <option value="selected_groups">拉进指定群聊</option>
              </select>
            </label>
            <label htmlFor={`${fieldId}-trigger`} className="grid gap-1 text-body">群聊触发方式
              <select id={`${fieldId}-trigger`} value={form.triggerMode} disabled={busy || form.visibilityScope !== 'selected_groups'}
                onChange={(event) => setForm((prev) => ({ ...prev, triggerMode: event.target.value as FormState['triggerMode'] }))}
                className={inputClass}>
                <option value="mention">仅 @机器人 或斜杠指令触发（推荐）</option>
                <option value="all">接收群内所有非加密消息</option>
              </select>
            </label>
          </div>
          {form.visibilityScope === 'selected_groups' && (
            <fieldset className="grid gap-1.5 rounded-md border border-divider p-2.5">
              <legend className="px-1 text-small text-ink-2">允许进入的群聊</legend>
              {(state.groups?.length ?? 0) === 0
                ? <p className="text-small text-ink-2">你尚未加入任何群聊。</p>
                : state.groups!.map((group) => (
                  <label key={group.id} className="flex cursor-pointer items-center gap-2 text-body text-ink">
                    <input type="checkbox" checked={form.allowedGroupIds.includes(group.id)}
                      onChange={() => toggleGroup(group.id)} />
                    <span>{group.name}</span>
                  </label>
                ))}
            </fieldset>
          )}
          <div className="grid gap-2 rounded-md border border-divider p-2.5">
            <span className="text-small font-medium text-ink-2">分层权限开关</span>
            <div className="flex items-center justify-between gap-2 text-body">
              <span>基础对话（私聊 / @回复 / 流式与确认卡）</span>
              <Switch label="基础对话权限" checked={form.basicChat} onCheckedChange={(checked) => setForm((prev) => ({ ...prev, basicChat: checked }))} />
            </div>
            <div className="flex items-center justify-between gap-2 text-body">
              <span>富媒体（上传图片与文件）</span>
              <Switch label="富媒体权限" checked={form.richMedia} onCheckedChange={(checked) => setForm((prev) => ({ ...prev, richMedia: checked }))} />
            </div>
            <div className="flex items-center justify-between gap-2 text-body">
              <span>房间动作（群公告与成员查询）</span>
              <Switch label="房间动作权限" checked={form.roomActions} onCheckedChange={(checked) => setForm((prev) => ({ ...prev, roomActions: checked }))} />
            </div>
            {form.editingBotId && (
              <div className="flex items-center justify-between gap-2 border-t border-divider pt-2 text-body">
                <span>启用该机器人</span>
                <Switch label="启用机器人" checked={form.enabled} onCheckedChange={(checked) => setForm((prev) => ({ ...prev, enabled: checked }))} />
              </div>
            )}
          </div>
          <div className="flex flex-wrap gap-2">
            <Button type="submit" variant="primary" disabled={busy}>{form.editingBotId ? '保存修改' : '确认创建'}</Button>
            <Button disabled={busy} onClick={() => setShowForm(false)}>取消</Button>
          </div>
        </form>
      )}

      {bots.length === 0 ? (
        <p className="rounded-md border border-dashed border-divider px-3 py-4 text-center text-small text-ink-2">
          当前账号尚未创建独立机器人，点击右上角「新建机器人」即可配置。
        </p>
      ) : (
        <ul className="grid gap-2.5">
          {bots.map((bot) => (
            <li key={bot.bot_id} data-testid={`account-bot-${bot.bot_id}`}
              className="flex flex-col gap-2 rounded-md border border-divider bg-surface p-3">
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex min-w-0 items-center gap-2">
                  <span aria-hidden="true" className="text-lg">{bot.avatar || '🤖'}</span>
                  <div className="min-w-0">
                    <div className="flex flex-wrap items-center gap-1.5">
                      <strong className="truncate text-body font-semibold text-ink">{bot.display_name}</strong>
                      <span className="rounded-sm bg-hover px-1.5 py-0.5 text-small text-ink-2">
                        {BOT_TYPE_LABELS[bot.bot_type] ?? bot.bot_type}
                      </span>
                      {!bot.enabled && <span className="rounded-sm bg-danger-surface px-1.5 py-0.5 text-small text-danger-text">已停用</span>}
                    </div>
                    <p className="num text-small text-ink-2">
                      #{bot.bot_id} · {bot.visibility_scope === 'selected_groups' ? `指定群聊（${bot.allowed_group_ids.length}）` : '仅自己私聊'}
                    </p>
                  </div>
                </div>
                <div className="flex flex-wrap items-center gap-1.5">
                  <Button disabled={busy} onClick={() => openEdit(bot)}>编辑</Button>
                  <Button disabled={busy} onClick={() => rotateToken(bot.bot_id)}><KeyRound size={14} aria-hidden="true" />轮换令牌</Button>
                  {confirmDeleteId === bot.bot_id ? (
                    <>
                      <Button variant="danger" disabled={busy} onClick={() => deleteBot(bot.bot_id)}>确认删除</Button>
                      <Button disabled={busy} onClick={() => setConfirmDeleteId(null)}>取消</Button>
                    </>
                  ) : (
                    <Button variant="danger-outline" disabled={busy} onClick={() => setConfirmDeleteId(bot.bot_id)}>
                      <Trash2 size={14} aria-hidden="true" />删除
                    </Button>
                  )}
                </div>
              </div>
              <div className="flex flex-wrap gap-1.5 text-small text-ink-2">
                <span className="rounded-sm border border-divider px-1.5 py-0.5">基础对话：{bot.permissions.basic_chat ? '开' : '关'}</span>
                <span className="rounded-sm border border-divider px-1.5 py-0.5">富媒体：{bot.permissions.rich_media ? '开' : '关'}</span>
                <span className="rounded-sm border border-divider px-1.5 py-0.5">房间动作：{bot.permissions.room_actions ? '开' : '关'}</span>
              </div>
            </li>
          ))}
        </ul>
      )}
      {status && <p role="status" className="text-small text-ink-2">{status}</p>}
    </section>
  );
}
