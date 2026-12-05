import { useMemo, useState } from 'react';
import { Lock, Search } from 'lucide-react';

import type { MemberSummary } from '../../bridge/types';
import { Avatar } from '../ui/avatar';
import { Button } from '../ui/button';
import { Switch } from '../ui/controls';
import { Dialog } from '../ui/dialog';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '../ui/tabs';
import { cn } from '../../lib/cn';
import { CommandFeedback, type CommandFeedbackProps } from '../CommandFeedback';

const forbiddenRoomChars = /[\\/:*?"<>|\s]/;
const utf8Encoder = new TextEncoder();

export function isValidRoomName(name: string): boolean {
  if (!name || name !== name.trim()) return false;
  const chars = Array.from(name);
  if (chars.length < 1 || chars.length > 32) return false;
  if (utf8Encoder.encode(name).length > 96) return false;
  if (forbiddenRoomChars.test(name)) return false;
  for (const ch of chars) {
    const code = ch.codePointAt(0) ?? 0;
    if (code < 0x20 || (code >= 0x7f && code <= 0x9f)) return false;
  }
  return true;
}

const fieldClass = 'h-10 w-full rounded-md border border-control bg-input px-3 text-body text-ink outline-none transition-colors duration-[var(--dur-hover)] placeholder:text-placeholder focus:border-accent focus-visible:outline-none';

const validPassword = (value: string) => value.trim() !== '' && utf8Encoder.encode(value).length <= 72;

function MemberPicker({ members, localUserCode, selectedCode, disabled, onPick }: {
  members: MemberSummary[]; localUserCode?: string; selectedCode: string; disabled?: boolean;
  onPick: (member: MemberSummary) => void;
}) {
  const [query, setQuery] = useState('');
  const candidates = useMemo(() => {
    const q = query.trim().toLowerCase();
    return members.filter((member) => {
      if (localUserCode && member.userCode.toLowerCase() === localUserCode.toLowerCase()) return false;
      if (!q) return true;
      return `${member.displayName} ${member.userCode}`.toLowerCase().includes(q);
    });
  }, [members, localUserCode, query]);

  if (members.length === 0) return null;

  return (
    <div className="flex flex-col gap-2">
      <div className="relative flex items-center">
        <Search size={15} aria-hidden="true" className="pointer-events-none absolute left-3 text-ink-3" />
        <input
          type="search"
          aria-label="搜索成员"
          placeholder="搜索成员昵称或用户代码"
          value={query}
          disabled={disabled}
          onChange={(event) => setQuery(event.target.value)}
          className={cn(fieldClass, 'h-9 pl-9 text-small')}
        />
      </div>
      <div role="list" aria-label="可选成员列表" className="scroll-thin flex max-h-36 flex-col gap-1 overflow-y-auto rounded-md border border-divider bg-bg p-1.5">
        {candidates.length === 0 ? (
          <p className="px-2 py-2 text-small text-ink-3">没有匹配的成员，也可以在下方直接输入代码。</p>
        ) : candidates.map((member) => {
          const selected = selectedCode.trim().toLowerCase() === member.userCode.toLowerCase();
          return (
            <button
              key={member.userCode}
              type="button"
              disabled={disabled}
              aria-pressed={selected}
              onClick={() => onPick(member)}
              className={cn('press flex w-full cursor-pointer items-center gap-2 rounded-sm px-2 py-1.5 text-left text-small',
                selected ? 'bg-active font-medium text-ink' : 'hover:bg-hover text-ink')}
            >
              <Avatar name={member.displayName} seed={member.userCode} size={28} online={member.online} ringClass={selected ? 'ring-active' : 'ring-bg'} />
              <span className="min-w-0 flex-1 truncate">{member.displayName}</span>
              <span className="num shrink-0 text-small text-ink-3">#{member.userCode}</span>
            </button>
          );
        })}
      </div>
    </div>
  );
}

export function StartPrivateDialog({ pending, feedback, members = [], localUserCode, onClose, onSubmit }: {
  pending: boolean; feedback: CommandFeedbackProps; members?: MemberSummary[]; localUserCode?: string;
  onClose: () => void; onSubmit: (code: string) => void;
}) {
  const [code, setCode] = useState('');
  const hintId = 'start-private-code-hint';
  return (
    <Dialog open title="发起私信" dismissible={!pending} onOpenChange={(open) => { if (!open) onClose(); }}>
      <form className="flex flex-col gap-4" onSubmit={(event) => { event.preventDefault(); if (code.trim() && !pending) onSubmit(code.trim()); }}>
        <MemberPicker members={members} localUserCode={localUserCode} selectedCode={code} disabled={pending}
          onPick={(member) => setCode(member.userCode)} />
        <div className="flex flex-col gap-1.5">
          <label className="flex flex-col gap-2 text-small text-ink-2">对方的用户代码
            <input className={fieldClass} aria-describedby={hintId} placeholder="例如 B001" value={code} onChange={(event) => setCode(event.target.value)} disabled={pending} required />
          </label>
          <p id={hintId} className="text-small text-ink-3">点选上方成员或直接输入对方的用户代码。</p>
        </div>
        <CommandFeedback {...feedback} />
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose} disabled={pending}>取消</Button>
          <Button type="submit" variant="primary" disabled={!code.trim() || pending}>打开会话</Button>
        </div>
      </form>
    </Dialog>
  );
}

export function CreateRoomDialog({ open, onOpenChange, pending, feedback, onSubmit }: {
  open: boolean; onOpenChange: (open: boolean) => void; pending: boolean; feedback: CommandFeedbackProps;
  onSubmit: (room: string, isPrivate: boolean, roomPassword: string, reset: () => void) => void;
}) {
  const [name, setName] = useState('');
  const [isPrivate, setIsPrivate] = useState(false);
  const [password, setPassword] = useState('');
  const trimmed = name.trim();
  const valid = isValidRoomName(trimmed);
  const invalidPassword = isPrivate && password !== '' && !validPassword(password);
  const nameHintId = 'create-room-name-hint';
  const passwordHintId = 'create-room-password-hint';
  const reset = () => { setName(''); setIsPrivate(false); setPassword(''); };
  const close = (next: boolean) => {
    if (pending) return;
    if (!next) setPassword('');
    onOpenChange(next);
  };
  return (
    <Dialog open={open} onOpenChange={close} title="新建频道" dismissible={!pending}>
      <form className="flex flex-col gap-4" onSubmit={(event) => { event.preventDefault(); if (valid && !invalidPassword && !pending) onSubmit(trimmed, isPrivate, password, reset); }}>
        <div className="flex flex-col gap-1.5">
          <label className="flex flex-col gap-2 text-small text-ink-2">频道名称
            <input aria-label="频道名称" aria-describedby={nameHintId} aria-invalid={Boolean(name) && !valid}
              className={fieldClass} value={name} onChange={(event) => setName(event.target.value)} autoFocus placeholder="例如 产品讨论 或 release_team" />
          </label>
          <p id={nameHintId} className={name && !valid ? 'text-small text-warning' : 'text-small text-ink-3'}>
            支持中文、字母、数字、下划线和连字符，1–32 字，不能含空格或 / \ : * ? &quot; &lt; &gt; |
          </p>
        </div>
        <div className="flex items-center justify-between gap-4 rounded-md bg-bg px-3 py-3">
          <span className="flex items-center gap-2 text-body text-ink"><Lock size={16} aria-hidden="true" className="text-ink-2" />私有频道</span>
          <Switch label="私有频道" checked={isPrivate} disabled={pending} onCheckedChange={(checked) => {
            setIsPrivate(checked);
            if (!checked) setPassword('');
          }} />
        </div>
        {isPrivate && (
          <div className="flex flex-col gap-1.5">
            <label className="flex flex-col gap-2 text-small text-ink-2">频道密码（可选）
              <input type="password" autoComplete="new-password" aria-describedby={passwordHintId} className={fieldClass} value={password}
                placeholder="例如 team-2026" disabled={pending} aria-invalid={invalidPassword} onChange={(event) => setPassword(event.target.value)} />
            </label>
            <p id={passwordHintId} className={invalidPassword ? 'text-small text-warning' : 'text-small text-ink-3'}>
              不能仅含空白，最多 72 字节。
            </p>
          </div>
        )}
        <CommandFeedback {...feedback} />
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={() => close(false)} disabled={pending}>取消</Button>
          <Button type="submit" variant="primary" aria-label="确认新建频道" disabled={!valid || invalidPassword || pending}>创建</Button>
        </div>
      </form>
    </Dialog>
  );
}

export function JoinRoomDialog({ room, pending, feedback, onClose, onSubmit }: {
  room: string; pending: boolean; feedback: CommandFeedbackProps;
  onClose: () => void; onSubmit: (password: string) => void;
}) {
  const [password, setPassword] = useState('');
  const valid = validPassword(password);
  return (
    <Dialog open onOpenChange={(open) => { if (!open && !pending) onClose(); }} title={`加入 #${room}`} dismissible={!pending}>
      <form className="flex flex-col gap-4" onSubmit={(event) => { event.preventDefault(); if (valid && !pending) onSubmit(password); }}>
        <label className="flex flex-col gap-2 text-small text-ink-2">频道密码
          <input type="password" autoComplete="current-password" className={fieldClass} required
            value={password} disabled={pending} onChange={(event) => setPassword(event.target.value)} />
        </label>
        {password !== '' && !valid && <p className="-mt-2 text-small text-warning">密码不能仅含空白，且最多 72 字节。</p>}
        <CommandFeedback {...feedback} />
        <div className="flex justify-end gap-2">
          <Button variant="ghost" onClick={onClose} disabled={pending}>取消</Button>
          <Button type="submit" variant="primary" disabled={!valid || pending}>加入</Button>
        </div>
      </form>
    </Dialog>
  );
}

export type RoomAction = 'invite' | 'remove_member' | 'delete' | 'grant_admin' | 'revoke_admin' | 'set_password';
export type RoomManageTab = 'members' | 'password' | 'danger';

export function RoomManageDialog({ open, onOpenChange, room, pending, feedback, tabFeedbacks, members = [], localUserCode, canDelete, canEditRoles, canSetPassword, onAction }: {
  open: boolean; onOpenChange: (open: boolean) => void; room: string; pending: boolean; feedback: CommandFeedbackProps;
  tabFeedbacks?: Record<RoomManageTab, CommandFeedbackProps>;
  members?: MemberSummary[]; localUserCode?: string;
  canDelete: boolean; canEditRoles: boolean; canSetPassword: boolean;
  onAction: (action: RoomAction, memberCode: string, reset: () => void, roomPassword?: string) => void;
}) {
  const [tab, setTab] = useState<RoomManageTab>('members');
  const [code, setCode] = useState('');
  const [password, setPassword] = useState('');
  const [confirmDelete, setConfirmDelete] = useState(false);
  const reset = () => setCode('');
  const memberFeedback = tabFeedbacks?.members ?? feedback;
  const passwordFeedback = tabFeedbacks?.password ?? feedback;
  const dangerFeedback = tabFeedbacks?.danger ?? feedback;
  const tabTriggerClass = 'press flex-1 cursor-pointer rounded-sm px-3 py-1.5 text-small font-medium text-ink-2 hover:text-ink data-[state=active]:bg-active data-[state=active]:text-ink';

  return (
    <Dialog open={open} onOpenChange={onOpenChange} title="频道管理" description={`管理 #${room} 的成员、密码与频道操作。`}>
      <Tabs value={tab} onValueChange={(next) => setTab(next as RoomManageTab)} className="flex flex-col gap-4">
        <TabsList aria-label="频道管理分页" className="grid grid-cols-3 gap-1 rounded-md bg-input p-1">
          <TabsTrigger value="members" className={tabTriggerClass}>成员</TabsTrigger>
          <TabsTrigger value="password" className={tabTriggerClass}>密码</TabsTrigger>
          <TabsTrigger value="danger" className={cn(tabTriggerClass, 'data-[state=active]:text-danger-text')}>危险操作</TabsTrigger>
        </TabsList>

        <TabsContent value="members" className="flex flex-col gap-4 outline-none">
          <MemberPicker members={members} localUserCode={localUserCode} selectedCode={code} disabled={pending}
            onPick={(member) => setCode(member.userCode)} />
          <div className="flex flex-col gap-1.5">
            <label className="flex flex-col gap-2 text-small text-ink-2">成员代码
              <input aria-label="成员代码" aria-describedby="manage-member-code-hint" className={fieldClass} placeholder="例如 B001" value={code} onChange={(event) => setCode(event.target.value)} />
            </label>
            <p id="manage-member-code-hint" className="text-small text-ink-3">可直接点选上方成员，或手动输入成员代码。</p>
          </div>
          <CommandFeedback {...memberFeedback} />
          <div className="flex flex-wrap justify-end gap-2">
            {canEditRoles && <>
              <Button variant="outline" disabled={!code.trim() || pending} onClick={() => onAction('revoke_admin', code.trim(), reset)}>撤销管理员</Button>
              <Button variant="outline" disabled={!code.trim() || pending} onClick={() => onAction('grant_admin', code.trim(), reset)}>设为管理员</Button>
            </>}
            <Button variant="outline" disabled={!code.trim() || pending} onClick={() => onAction('remove_member', code.trim(), reset)}>移除成员</Button>
            <Button variant="primary" disabled={!code.trim() || pending} onClick={() => onAction('invite', code.trim(), reset)}>邀请成员</Button>
          </div>
        </TabsContent>

        <TabsContent value="password" className="flex flex-col gap-4 outline-none">
          {canSetPassword ? (
            <>
              <div className="flex flex-col gap-1.5">
                <label className="flex flex-col gap-2 text-small text-ink-2">新频道密码
                  <input type="password" autoComplete="new-password" aria-describedby="manage-room-password-hint" className={fieldClass} value={password}
                    placeholder="例如 team-2026" aria-invalid={password !== '' && !validPassword(password)} disabled={pending} onChange={(event) => setPassword(event.target.value)} />
                </label>
                <p id="manage-room-password-hint" className={password !== '' && !validPassword(password) ? 'text-small text-warning' : 'text-small text-ink-3'}>
                  不能仅含空白，最多 72 字节。
                </p>
              </div>
              <CommandFeedback {...passwordFeedback} />
              <div className="flex justify-end gap-2">
                <Button variant="outline" disabled={pending} onClick={() => onAction('set_password', '', () => setPassword(''), '')}>清除密码</Button>
                <Button variant="primary" disabled={pending || !validPassword(password)} onClick={() => onAction('set_password', '', () => setPassword(''), password)}>更新密码</Button>
              </div>
            </>
          ) : (
            <p className="rounded-md bg-bg px-3 py-3 text-small text-ink-2">只有私有频道的房主或频道管理员可以设置或清除密码。</p>
          )}
        </TabsContent>

        <TabsContent value="danger" className="flex flex-col gap-4 outline-none">
          {canDelete ? (
            <section aria-label="危险操作区" className="flex flex-col gap-3 rounded-md border border-danger-border bg-danger-surface p-4">
              <div>
                <h3 className="text-body font-medium text-danger-text">删除频道</h3>
                <p className="mt-1 text-small text-ink-2">删除后频道内的消息与附件对所有成员不可见，无法恢复。</p>
              </div>
              <CommandFeedback {...dangerFeedback} />
              {confirmDelete ? (
                <div className="flex justify-end gap-2">
                  <Button variant="ghost" onClick={() => setConfirmDelete(false)}>取消</Button>
                  <Button variant="danger" disabled={pending} onClick={() => onAction('delete', '', reset)}>确认删除 #{room}</Button>
                </div>
              ) : (
                <div className="flex justify-end"><Button variant="danger-outline" disabled={pending} onClick={() => setConfirmDelete(true)}>删除频道</Button></div>
              )}
            </section>
          ) : (
            <p className="rounded-md bg-bg px-3 py-3 text-small text-ink-2">只有房主或频道创建者可以删除此频道。</p>
          )}
        </TabsContent>
      </Tabs>
    </Dialog>
  );
}

export type AdminAction = 'mute' | 'kick';

export function MemberDialog({ member, localUserCode, canManage, feedback, pending, onOpenChange, onDirect, onAdmin }: {
  member: MemberSummary | null; localUserCode: string; canManage: boolean; feedback: CommandFeedbackProps; pending: boolean;
  onOpenChange: (open: boolean) => void; onDirect: (member: MemberSummary) => void; onAdmin: (action: AdminAction, member: MemberSummary) => void;
}) {
  const isLocal = member?.userCode === localUserCode;
  return (
    <Dialog open={member !== null} onOpenChange={onOpenChange} title="成员资料">
      {member && (
        <div className="flex flex-col items-center gap-3 text-center">
          <Avatar name={member.displayName} seed={member.userCode} size={80} online={member.online} ringClass="ring-elevated" />
          <div>
            <strong className="block text-title font-semibold text-ink">{member.displayName}#{member.userCode}</strong>
            <p className="mt-1 text-small text-ink-2">{member.admin ? '管理员' : '普通成员'} · {member.online ? '在线' : '离线'}</p>
          </div>
          <div className="mt-2 flex w-full flex-wrap justify-center gap-2">
            {!isLocal && <Button variant="primary" onClick={() => onDirect(member)}>私聊</Button>}
            {canManage && !isLocal && !member.admin && <>
              <Button variant="outline" disabled={pending} onClick={() => onAdmin('mute', member)}>禁言/解禁</Button>
              <Button variant="danger-outline" disabled={pending} onClick={() => onAdmin('kick', member)}>踢出</Button>
            </>}
          </div>
          <CommandFeedback {...feedback} />
        </div>
      )}
    </Dialog>
  );
}

export function AdminConfirmDialog({ pendingAction, busy, onCancel, onConfirm }: {
  pendingAction: { action: AdminAction; member: MemberSummary } | null; busy: boolean; onCancel: () => void; onConfirm: () => void;
}) {
  const kick = pendingAction?.action === 'kick';
  return (
    <Dialog open={pendingAction !== null} onOpenChange={(open) => { if (!open) onCancel(); }} title={kick ? '确认踢出成员' : '确认切换禁言'}>
      {pendingAction && <>
        <p className="text-body text-ink"><strong className="font-semibold">{pendingAction.member.displayName}#{pendingAction.member.userCode}</strong></p>
        <p className="mt-1 text-small text-ink-2">{kick ? '确定要将该成员踢出当前频道吗？' : '确定要切换该成员的禁言状态吗？'}</p>
        <div className="mt-6 flex justify-end gap-2">
          <Button variant="ghost" onClick={onCancel}>取消</Button>
          <Button variant={kick ? 'danger' : 'primary'} disabled={busy} onClick={onConfirm}>确认</Button>
        </div>
      </>}
    </Dialog>
  );
}
