import { useEffect, useId, useRef, useState } from 'react';
import { ChevronDown } from 'lucide-react';

import { createCommand } from '../bridge/chatBridge';
import type { BotPersonaBody, BotPersonaSummary, ChatBridgeClient, CommandResult } from '../bridge/types';
import { Button } from '../components/ui/button';
import { DropdownMenu } from '../components/ui/menu';
import { inputClass } from './BotSettingsSection';

const blank: BotPersonaBody = { persona_id: '', bot_user_code: '', system_prompt: '', custom_error_message: '' };

export function BotPersonaSection({ bridge }: { bridge: ChatBridgeClient }) {
  const fieldId = useId();
  const [fields, setFields] = useState(blank);
  // 最近一次从账号读取或保存成功的人格编号与版本号；当前编号与它相同时按该版本保存，否则按新建保存。
  const [loaded, setLoaded] = useState<{ id: string; revision: number }>();
  const revision = loaded?.id === fields.persona_id ? loaded.revision : 0;
  const [choices, setChoices] = useState<BotPersonaSummary[]>([]);
  const [busy, setBusy] = useState(false);
  const [confirmingDelete, setConfirmingDelete] = useState(false);
  const [status, setStatus] = useState('');
  const pending = useRef<{ id: string; accept(data: NonNullable<CommandResult['botPersona']>): void } | undefined>(undefined);

  useEffect(() => bridge.subscribeCommandResult((result) => {
    const request = pending.current;
    if (result.id !== request?.id) return;
    pending.current = undefined;
    setBusy(false);
    if (!result.ok || !result.botPersona) {
      setStatus(result.error?.message ?? '账号人格响应无效');
      return;
    }
    request.accept(result.botPersona);
  }), [bridge]);

  const run = (type: string, payload: Record<string, unknown>, working: string,
    accept: (data: NonNullable<CommandResult['botPersona']>) => void) => {
    const command = createCommand(type, payload);
    pending.current = { id: command.id, accept };
    setBusy(true);
    setConfirmingDelete(false);
    setStatus(working);
    bridge.dispatch(command);
  };
  const reference = (id: string) => JSON.stringify({ persona_id: id });
  const list = () => run('botPersona.list', {}, '正在读取账号人格列表。', (data) => {
    setChoices(data.personas as BotPersonaSummary[]);
    setStatus('');
  });
  const read = (id: string) => run('botPersona.get', { content: reference(id) }, '正在读取账号人格。', (data) => {
    const persona = data.persona as BotPersonaBody;
    setFields(persona);
    setLoaded({ id: persona.persona_id, revision: data.revision as number });
    setStatus('已从账号读取');
  });
  const save = () => {
    const id = fields.persona_id;
    run('botPersona.save', {
      revision, content: JSON.stringify({ ...fields, bot_user_code: fields.bot_user_code.trim() })
    }, '正在保存账号人格。', (data) => {
      setLoaded({ id, revision: data.revision as number });
      setStatus('已保存到账号');
    });
  };
  const remove = () => run('botPersona.delete', { content: reference(fields.persona_id) }, '正在从账号删除。', () => {
    setFields(blank);
    setLoaded(undefined);
    setStatus('已从账号删除');
  });
  const change = (key: keyof BotPersonaBody, value: string) => {
    setFields((previous) => ({ ...previous, [key]: value }));
  };
  const text = [
    { key: 'persona_id', label: '人格编号' },
    { key: 'bot_user_code', label: '机器人账号编号' }
  ] as const;

  return <form className="grid gap-3 rounded-[10px] border border-divider bg-sidebar p-4" aria-labelledby={`${fieldId}-title`}
    onSubmit={(event) => { event.preventDefault(); if (!busy) save(); }}>
    <h3 id={`${fieldId}-title`} className="font-medium">账号人格</h3>
    <p className="text-small text-ink-2">人格保存在你的账号里，服务器加密存放。保存后由 AstrBot 插件在下一个同步周期写入 AstrBot。
      人格编号不要与 AstrBot 里已有的人格重名，否则插件会拒绝写入。</p>
    <div className="flex flex-wrap gap-2">
      <DropdownMenu
        trigger={<Button disabled={busy}>读取列表 <ChevronDown size={16} aria-hidden="true" /></Button>}
        onOpenChange={(open) => { if (open && !busy) list(); }}
        contentClassName="scroll-thin max-h-[var(--radix-dropdown-menu-content-available-height)] overflow-y-auto"
        items={choices.length ? choices.map((choice) => ({
          label: `${choice.persona_id}（机器人 ${choice.bot_user_code}）`, onSelect: () => read(choice.persona_id)
        })) : [{ label: busy ? '正在读取' : status || '账号里暂无人格', disabled: true, onSelect: () => undefined }]}
      />
    </div>
    {text.map((field) => <label key={field.key} htmlFor={`${fieldId}-${field.key}`} className="grid gap-1 text-body">{field.label}
      <input id={`${fieldId}-${field.key}`} name={field.key} className={inputClass} autoComplete="off"
        value={fields[field.key]} disabled={busy} onChange={(event) => change(field.key, event.target.value)} />
    </label>)}
    <label htmlFor={`${fieldId}-system_prompt`} className="grid gap-1 text-body">系统提示词
      <textarea id={`${fieldId}-system_prompt`} name="system_prompt" className={inputClass} rows={4}
        value={fields.system_prompt} disabled={busy} onChange={(event) => change('system_prompt', event.target.value)} />
    </label>
    <label htmlFor={`${fieldId}-custom_error_message`} className="grid gap-1 text-body">自定义出错回复
      <textarea id={`${fieldId}-custom_error_message`} name="custom_error_message" className={inputClass} rows={2}
        value={fields.custom_error_message} disabled={busy} onChange={(event) => change('custom_error_message', event.target.value)} />
    </label>
    <div className="flex flex-wrap items-center gap-2">
      <Button type="submit" variant="primary" disabled={busy}>保存人格到账号</Button>
      {confirmingDelete
        ? <>
          <span className="text-small text-danger-text">确认从账号删除“{fields.persona_id}”？</span>
          <Button variant="danger" disabled={busy} onClick={remove}>确认删除</Button>
          <Button disabled={busy} onClick={() => setConfirmingDelete(false)}>取消</Button>
        </>
        : <Button variant="danger-outline" disabled={busy || revision === 0} onClick={() => setConfirmingDelete(true)}>从账号删除人格</Button>}
    </div>
    {status && <p role="status" className="text-small text-ink-2">{status}</p>}
  </form>;
}
