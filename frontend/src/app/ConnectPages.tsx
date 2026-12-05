import { useEffect, useRef, useState, type InputHTMLAttributes, type ReactNode } from 'react';
import { ArrowLeft, ArrowRight, Cable, Check, ChevronDown, Globe, House, KeyRound, Loader2, Lock, RefreshCw, Server, ShieldCheck, Users, Wifi } from 'lucide-react';

import { createCommand } from '../bridge/chatBridge';
import type { BridgeState, ChatBridgeClient, LanDiscoveredHost } from '../bridge/types';
import { LChatMark, LChatWordmark } from '../components/brand/LChatBrand';
import { Button } from '../components/ui/button';
import { IconButton } from '../components/ui/icon-button';
import { JoinCodeInput } from '../components/connect/JoinCodeInput';
import { useCountdown } from '../hooks/useCountdown';
import { cn } from '../lib/cn';
import { joinCodeLength } from '../lib/joinCode';

export type ConnectionMode = 'remote' | 'guest' | 'tunnel';
const discoveryRefreshIntervalMs = 3000;
/** How long a selected host may stay missing from the scan list before the selection is dropped. */
const selectedHostGraceMs = 10_000;

const inputClass = 'h-10 w-full min-w-0 rounded-[8px] border-[0.5px] border-divider bg-input px-3 text-body text-ink outline-none transition-ui transition-colors placeholder:text-placeholder focus:border-accent';

/** Centred page used by every pre-workspace screen. */
function PageFrame({ children, wide = false }: { children: ReactNode; wide?: boolean }) {
  return (
    <main className="scroll-thin flex h-full w-full justify-center overflow-y-auto px-4 py-8 text-ink">
      <section className={cn('my-auto flex w-full flex-col gap-5 rounded-[14px] border-[0.5px] border-divider bg-sidebar p-6', wide ? 'max-w-[720px]' : 'max-w-[460px]')}>
        {children}
      </section>
    </main>
  );
}

function Field({ id, label, hint, ...props }: { id: string; label: string; hint?: string } & InputHTMLAttributes<HTMLInputElement>) {
  const hintId = hint ? `${id}-hint` : undefined;
  return (
    <div className="flex flex-col gap-1">
      <label htmlFor={id} className="text-small font-medium text-ink-2">{label}</label>
      <input id={id} aria-describedby={hintId} className={inputClass} {...props} />
      {hint && <p id={hintId} className="text-small text-ink-3">{hint}</p>}
    </div>
  );
}

function PageHeader({ title, onBack, busy }: { title: string; onBack: () => void; busy: boolean }) {
  return (
    <header className="-ml-2 flex items-center gap-2">
      <IconButton label="返回模式选择" tooltip="返回" onClick={onBack} disabled={busy}><ArrowLeft size={20} aria-hidden="true" /></IconButton>
      <h1 className="text-title font-semibold">{title}</h1>
    </header>
  );
}

function ConnectionStatus({ state }: { state: BridgeState }) {
  const message = state.connection.lastError?.message;
  // A refused join code is explained next to the code cells instead.
  if (state.connection.lastError?.joinFailure) return null;
  if (!message) return <p className="text-small text-ink-2">{state.connection.statusText}</p>;
  return <p role="alert" className="rounded-md bg-hover px-3 py-2 text-small text-danger-text">{message}</p>;
}

export function ModeSelectionPage({ onOnline, onLan, onRemote, onTunnel, lastMode }: {
  onOnline: () => void;
  onLan: () => void;
  onRemote: () => void;
  onTunnel: () => void;
  lastMode?: 'online' | 'lan' | null;
}) {
  const [moreOpen, setMoreOpen] = useState(false);
  const primaryCards: { label: string; icon: ReactNode; title: string; copy: string; onClick: () => void; recent?: boolean }[] = [
    {
      label: 'online-mode',
      icon: <Globe size={20} />,
      title: '在线账号登录',
      copy: '连接自建在线服务器，支持跨网络聊天、云端恢复备份与 AI Bot',
      onClick: onOnline,
      recent: lastMode === 'online'
    },
    {
      label: 'lan-mode',
      icon: <Wifi size={20} />,
      title: '局域网聊天',
      copy: '同一局域网零注册创建本地聊天室，或加入附近房主',
      onClick: onLan,
      recent: lastMode === 'lan'
    }
  ];
  const secondaryCards: { label: string; icon: ReactNode; title: string; copy: string; onClick: () => void }[] = [
    { label: 'remote-mode', icon: <Server size={20} />, title: '远程服务器', copy: '手动填写局域网或远程服务器 IP、端口与公开证书', onClick: onRemote },
    { label: 'tunnel-mode', icon: <Cable size={20} />, title: '通过 TCP 隧道加入', copy: '使用外部隧道提供的地址、端口和公开证书', onClick: onTunnel }
  ];
  return (
    <main className="scroll-thin flex h-full w-full justify-center overflow-y-auto bg-bg px-6 py-10 text-ink">
      <section aria-label="LetsChat" className="my-auto flex w-full max-w-[420px] flex-col gap-7">
        <header className="flex flex-col gap-1.5">
          <LChatWordmark className="h-10 w-auto self-start text-ink" label="LChat 标识" />
          <span className="text-small text-ink-2">在线账号与局域网聊天合二为一 · 默认端到端加密</span>
        </header>
        <ul className="flex flex-col gap-2 text-small text-ink-2">
          <li className="flex items-center gap-2"><ShieldCheck size={14} aria-hidden="true" className="shrink-0 text-ink-3" />TLS 传输 · 证书指纹校验</li>
          <li className="flex items-center gap-2"><Lock size={14} aria-hidden="true" className="shrink-0 text-ink-3" />MLS 群聊、私聊与文件助手默认端到端加密</li>
          <li className="flex items-center gap-2"><Users size={14} aria-hidden="true" className="shrink-0 text-ink-3" />随时在在线账号与局域网模式之间自由切换</li>
        </ul>
        <div className="flex flex-col gap-2">
          <h1 className="px-1 text-small font-medium text-ink-3">选择连接模式</h1>
          <div className="overflow-hidden rounded-[12px] border-[0.5px] border-divider bg-sidebar">
            {primaryCards.map((card) => (
              <button key={card.label} type="button" aria-label={card.label} onClick={card.onClick}
                className="press group flex min-h-[64px] w-full cursor-pointer items-center gap-3 border-t border-divider px-3.5 py-3 text-left transition-colors first:border-t-0 hover:bg-hover">
                <span aria-hidden="true" className="shrink-0 text-ink-3">{card.icon}</span>
                <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                  <span className="flex items-center gap-2">
                    <strong className="text-body font-medium text-ink">{card.title}</strong>
                    {card.recent && <span className="rounded-full bg-accent-soft px-2 py-0.5 text-[11px] font-medium text-accent-text">上次使用</span>}
                  </span>
                  <span className="text-small leading-snug text-ink-3">{card.copy}</span>
                </span>
                <ArrowRight size={15} aria-hidden="true" className="shrink-0 text-ink-3 transition-transform transition-ui group-hover:translate-x-0.5" />
              </button>
            ))}
          </div>
          <div className="mt-1 flex flex-col gap-2">
            <button type="button" aria-expanded={moreOpen} aria-controls="more-connection-modes"
              onClick={() => setMoreOpen((open) => !open)}
              className="press flex h-9 w-full cursor-pointer items-center justify-between rounded-[10px] border-[0.5px] border-divider bg-sidebar px-3.5 text-small font-medium text-ink-2 hover:bg-hover hover:text-ink">
              <span>更多连接方式</span>
              <ChevronDown size={15} aria-hidden="true" className={cn('shrink-0 text-ink-3 transition-transform transition-ui', moreOpen && 'rotate-180')} />
            </button>
            {moreOpen && (
              <div id="more-connection-modes" className="overflow-hidden rounded-[12px] border-[0.5px] border-divider bg-sidebar">
                {secondaryCards.map((card) => (
                  <button key={card.label} type="button" aria-label={card.label} onClick={card.onClick}
                    className="press group flex min-h-[56px] w-full cursor-pointer items-center gap-3 border-t border-divider px-3.5 py-2.5 text-left transition-colors first:border-t-0 hover:bg-hover">
                    <span aria-hidden="true" className="shrink-0 text-ink-3">{card.icon}</span>
                    <span className="flex min-w-0 flex-1 flex-col">
                      <strong className="text-body font-medium text-ink">{card.title}</strong>
                      <span className="text-small leading-snug text-ink-3">{card.copy}</span>
                    </span>
                    <ArrowRight size={15} aria-hidden="true" className="shrink-0 text-ink-3 transition-transform transition-ui group-hover:translate-x-0.5" />
                  </button>
                ))}
              </div>
            )}
          </div>
        </div>
      </section>
    </main>
  );
}

export function LanModePage({ onBack, onSwitchOnline, onLocalHost, onGuest, hostAvailable, hostUnavailableReason }: {
  onBack: () => void;
  onSwitchOnline: () => void;
  onLocalHost: () => void;
  onGuest: () => void;
  hostAvailable: boolean;
  hostUnavailableReason: string;
}) {
  const cards: { label: string; icon: ReactNode; title: string; copy: string; onClick: () => void; disabled?: boolean }[] = [
    {
      label: 'local-host-mode',
      icon: <House size={20} />,
      title: '创建本地聊天室',
      copy: hostAvailable ? '在当前电脑启动房主服务，支持自动发现与 4 位入房码' : hostUnavailableReason,
      onClick: onLocalHost,
      disabled: !hostAvailable
    },
    {
      label: 'guest-mode',
      icon: <Wifi size={20} />,
      title: '加入局域网聊天室',
      copy: '自动发现附近房主，或输入 4 位入房码加入',
      onClick: onGuest
    }
  ];
  return (
    <PageFrame>
      <PageHeader title="局域网聊天" onBack={onBack} busy={false} />
      <p className="text-small text-ink-2">同一局域网或虚拟局域网内零注册开房聊天，消息与文件默认端到端加密。</p>
      {!hostAvailable && (
        <p role="status" className="rounded-md border border-divider bg-bg px-3 py-2 text-small text-warning">
          {hostUnavailableReason}
        </p>
      )}
      <div className="overflow-hidden rounded-[12px] border-[0.5px] border-divider bg-bg">
        {cards.map((card) => (
          <button key={card.label} type="button" aria-label={card.label} onClick={card.onClick} disabled={card.disabled}
            className="press group flex min-h-[62px] w-full cursor-pointer items-center gap-3 border-t border-divider px-3.5 py-3 text-left transition-colors first:border-t-0 hover:bg-hover disabled:cursor-not-allowed disabled:opacity-50">
            <span aria-hidden="true" className="shrink-0 text-ink-3">{card.icon}</span>
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
              <strong className="text-body font-medium text-ink">{card.title}</strong>
              <span className="text-small leading-snug text-ink-3">{card.copy}</span>
            </span>
            <ArrowRight size={15} aria-hidden="true" className="shrink-0 text-ink-3 transition-transform transition-ui group-hover:translate-x-0.5" />
          </button>
        ))}
      </div>
      <div className="flex justify-between pt-1">
        <Button variant="ghost" size="sm" onClick={onSwitchOnline}>切换到在线账号登录</Button>
      </div>
    </PageFrame>
  );
}

export function OnlineAccountPage({ bridge, state, onBack, onSwitchLan }: {
  bridge: ChatBridgeClient;
  state: BridgeState;
  onBack?: () => void;
  onSwitchLan?: () => void;
}) {
  const saved = state.savedConnections?.online ?? state.savedConnection;
  const [register, setRegister] = useState(false);
  const [serverIp, setServerIp] = useState(saved.serverIp);
  const [serverPort, setServerPort] = useState(String(saved.serverPort || 8888));
  const [username, setUsername] = useState(saved.username);
  const [userCode, setUserCode] = useState('');
  const [password, setPassword] = useState('');
  const [error, setError] = useState('');
  const [serverOpen, setServerOpen] = useState(() => !saved.serverIp.trim());
  const request = useRef('');
  const busy = state.connection.phase === 'connecting' || state.connection.phase === 'reconnecting';
  const validPort = /^\d+$/.test(serverPort) && Number(serverPort) >= 1 && Number(serverPort) <= 65535;
  const passwordLength = new TextEncoder().encode(password).length;
  const valid = Boolean(serverIp.trim() && username.trim() && password.trim()) && validPort &&
    passwordLength >= 8 && passwordLength <= 72 && (!register || /^[A-Za-z0-9]{3,16}$/.test(userCode));
  useEffect(() => bridge.subscribeCommandResult((result) => {
    if (result.id !== request.current) return;
    request.current = '';
    if (!result.ok) setError(result.error?.message ?? '无法连接在线服务器。');
  }), [bridge]);

  return (
    <main className="scroll-thin flex h-full w-full justify-center overflow-y-auto bg-bg px-6 py-10 text-ink">
      <section aria-label={register ? '创建账号' : '登录'} className="my-auto flex w-full max-w-[380px] flex-col gap-6">
      <header className="flex items-center gap-2.5">
        {onBack && <IconButton label="返回模式选择" tooltip="切换模式" onClick={onBack} disabled={busy}><ArrowLeft size={20} aria-hidden="true" /></IconButton>}
        <LChatMark className="size-10 shrink-0" />
        <h1 className="text-[20px] font-semibold tracking-tight">{register ? '创建账号' : '登录'}</h1>
      </header>
      <form className="flex flex-col gap-4" onSubmit={(event) => {
        event.preventDefault();
        if (!valid || busy || request.current) return;
        const command = createCommand('session.connectOnline', {
          serverIp: serverIp.trim(), serverPort: Number(serverPort), username: username.trim(),
          password, register, ...(register ? { userCode } : {})
        });
        setError('');
        request.current = command.id;
        bridge.dispatch(command);
      }}>
        <div className="rounded-[8px] border-[0.5px] border-divider bg-sidebar">
          <button type="button" aria-expanded={serverOpen} aria-label="更改服务器" disabled={busy}
            onClick={() => setServerOpen((open) => !open)}
            className="press flex w-full cursor-pointer items-center gap-2 rounded-[8px] px-3 py-2.5 text-left">
            <Server size={16} aria-hidden="true" className="shrink-0 text-ink-3" />
            <span className="min-w-0 flex-1 truncate text-small text-ink-2">服务器
              <span className="num ml-1 text-ink">{serverIp.trim() || '未填写'}{serverPort ? `:${serverPort}` : ''}</span>
            </span>
            <span className="shrink-0 text-small text-accent-text">{serverOpen ? '收起' : '更改'}</span>
          </button>
          {serverOpen && <div className="grid grid-cols-[1fr_100px] gap-3 px-3 pb-3">
            <Field id="online-server" label="服务器地址" value={serverIp} autoComplete="off" disabled={busy}
              placeholder="例如 chat.example.com" onChange={(event) => setServerIp(event.target.value)} />
            <Field id="online-port" label="端口" value={serverPort} inputMode="numeric" autoComplete="off" disabled={busy}
              placeholder="例如 8888" onChange={(event) => setServerPort(event.target.value)} />
          </div>}
          {serverOpen && serverPort && !validPort && (
            <p role="status" className="px-3 pb-3 text-small text-warning">端口需为 1–65535 之间的数字。</p>
          )}
        </div>
        <Field id="online-username" label="用户名" name="username" autoComplete="username" spellCheck={false}
          placeholder="例如 小明 或 Alice" required value={username} disabled={busy} onChange={(event) => setUsername(event.target.value)} />
        {register && <Field id="online-user-code" label="用户代码" value={userCode} autoComplete="off" required disabled={busy}
          placeholder="例如 A001" hint="3–16 位字母或数字，其他人可用它发起私信。" onChange={(event) => setUserCode(event.target.value)} />}
        <Field id="online-password" label="密码" name="password" type="password" autoComplete={register ? 'new-password' : 'current-password'}
          placeholder={register ? '至少 8 位字符' : '输入账号密码'} hint={register ? '8–72 个 UTF-8 字节。' : undefined}
          required value={password} disabled={busy} onChange={(event) => setPassword(event.target.value)} />
        {passwordLength > 0 && (passwordLength < 8 || passwordLength > 72) && (
          <p role="status" className="text-small text-warning">密码需 8–72 个 UTF-8 字节，当前为 {passwordLength} 字节。</p>
        )}
        {register && userCode.trim() !== '' && !/^[A-Za-z0-9]{3,16}$/.test(userCode) && (
          <p role="status" className="text-small text-warning">用户代码需为 3–16 位字母或数字。</p>
        )}
        {register && <p className="text-small text-ink-2">密码为 8–72 个 UTF-8 字节。其他人可通过用户代码发起私信。</p>}
        {error ? <p role="alert" className="text-small text-danger-text">{error}</p> : state.connection.phase !== 'idle' && <ConnectionStatus state={state} />}
        <div className="flex flex-col gap-2 pt-1">
          <Button variant="primary" type="submit" className="w-full" disabled={!valid || busy}>{register ? '注册并登录' : '登录'}</Button>
          <Button variant="ghost" className="w-full" disabled={busy} onClick={() => {
            setError(''); setPassword(''); setRegister(!register);
          }}>{register ? '返回登录' : '注册账号'}</Button>
          {onSwitchLan && (
            <Button variant="ghost" size="sm" className="w-full text-ink-2" disabled={busy} onClick={onSwitchLan}>
              切换到局域网聊天
            </Button>
          )}
        </div>
      </form>
      </section>
    </main>
  );
}

export function RemoteConnectionPage({ bridge, state, mode, onBack }: {
  bridge: ChatBridgeClient;
  state: BridgeState;
  mode: ConnectionMode;
  onBack: () => void;
}) {
  const guest = mode === 'guest';
  const tunnel = mode === 'tunnel';
  const savedLan = state.savedConnections?.lan ?? state.savedConnection;
  const [serverIp, setServerIp] = useState(savedLan.serverIp || '127.0.0.1');
  const [serverPort, setServerPort] = useState(String(savedLan.serverPort || 8888));
  const [username, setUsername] = useState(() => guest || tunnel ? 'Bob' : (savedLan.username || 'Alice'));
  const [userCode, setUserCode] = useState(() => guest || tunnel ? 'B001' : (savedLan.userCode || 'A001'));
  const [caFile, setCaFile] = useState(savedLan.caFile);
  const [certificateError, setCertificateError] = useState('');
  const certificateRequest = useRef('');
  const certificateName = caFile.split(/[\\/]/).at(-1);
  const [selectedHostId, setSelectedHostId] = useState('');
  const [manualEntry, setManualEntry] = useState(!guest);
  const [fingerprintConfirmed, setFingerprintConfirmed] = useState(false);
  const [joinCode, setJoinCode] = useState('');
  const [shakeToken, setShakeToken] = useState(0);
  const [failureToken, setFailureToken] = useState(0);
  const [connectError, setConnectError] = useState<{ code: string; message: string } | null>(null);
  const connectRequest = useRef('');
  const busy = state.connection.phase === 'connecting' || state.connection.phase === 'reconnecting';
  const validPort = Number.isInteger(Number(serverPort)) && Number(serverPort) >= 1 && Number(serverPort) <= 65535;
  const discovery = state.lanDiscovery ?? { scanning: false, hosts: [] };
  // Each scan republishes the host list; remember the last snapshot of the selected host so a
  // round that starts before the owner broadcasts cannot cancel the selection mid-check.
  const liveHost = discovery.hosts.find((host) => host.id === selectedHostId);
  const lastHost = useRef<LanDiscoveredHost | null>(null);
  if (liveHost) lastHost.current = liveHost;
  const selectedHost = liveHost ?? (selectedHostId ? lastHost.current : null);
  const selectedHostMissing = Boolean(selectedHost) && !liveHost;
  const showManualFields = !guest || manualEntry || !selectedHost;
  const joiningHost = guest && selectedHost && !manualEntry;

  useEffect(() => bridge.subscribeCommandResult((result) => {
    if (result.id !== connectRequest.current) return;
    connectRequest.current = '';
    if (!result.ok) setConnectError({ code: result.error?.code ?? '', message: result.error?.message ?? '无法连接聊天室' });
  }), [bridge]);

  // A refused code empties the cells and shakes them; a lock keeps them shut until it runs out.
  const failure = state.connection.phase === 'error' ? state.connection.lastError?.joinFailure : undefined;
  const failed = failure !== undefined;
  const attemptsLeft = failure?.attemptsLeft;
  const lockSeconds = failure?.lockSeconds ?? 0;
  useEffect(() => {
    if (!failed) return;
    setJoinCode('');
    setShakeToken((token) => token + 1);
    setFailureToken((token) => token + 1);
  }, [failed, attemptsLeft, lockSeconds, state.connection.lastError?.message]);
  const lockLeft = useCountdown(lockSeconds, String(failureToken));
  const locked = failed && lockSeconds > 0 && lockLeft > 0;

  useEffect(() => bridge.subscribeCommandResult((result) => {
    if (result.id !== certificateRequest.current) return;
    certificateRequest.current = '';
    if (!result.ok) setCertificateError(result.error?.message ?? '无法选择公开证书');
    else if (result.certificateFile) setCaFile(result.certificateFile);
  }), [bridge]);

  function chooseCertificate() {
    if (certificateRequest.current) return;
    setCertificateError('');
    const command = createCommand('session.chooseCertificate', {});
    certificateRequest.current = command.id;
    bridge.dispatch(command);
  }

  useEffect(() => {
    if (!guest) return;
    const discover = () => bridge.dispatch(createCommand('session.discoverLanHosts', {}));
    discover();
    const interval = window.setInterval(discover, discoveryRefreshIntervalMs);
    return () => window.clearInterval(interval);
  }, [bridge, guest]);

  // A host that really stopped advertising cannot stay selected, but a single scan round is not
  // proof: only drop it after the grace window, and let a fresh selection redo the fingerprint check.
  const hostIds = discovery.hosts.map((host) => host.id).join(',');
  useEffect(() => {
    if (!selectedHostId || discovery.hosts.some((host) => host.id === selectedHostId)) return undefined;
    const timer = window.setTimeout(() => setSelectedHostId((current) => (current === selectedHostId ? '' : current)), selectedHostGraceMs);
    return () => window.clearTimeout(timer);
  }, [selectedHostId, hostIds, discovery.hosts]);

  function send(command: ReturnType<typeof createCommand>) {
    connectRequest.current = command.id;
    setConnectError(null);
    bridge.dispatch(command);
  }

  function connect(code = joinCode, confirmed = fingerprintConfirmed) {
    if (busy || locked || !username.trim() || !userCode.trim()) return;
    const joinPart = code.length === joinCodeLength ? { joinCode: code } : {};
    if (joiningHost) {
      if (!selectedHost.known && !confirmed) return;
      send(createCommand('session.connectDiscoveredHost', {
        hostId: selectedHost.id, username: username.trim(), userCode: userCode.trim(), ...joinPart,
        ...(confirmed ? { fingerprintSha256: selectedHost.fingerprintSha256 } : {})
      }));
      return;
    }
    if (!serverIp.trim() || !validPort) return;
    send(createCommand('session.connectRemote', {
      serverIp: serverIp.trim(), serverPort: Number(serverPort), username: username.trim(),
      userCode: userCode.trim(), caFile: caFile.trim(), ...joinPart,
      ...(tunnel ? { tlsServerName: 'localhost' } : {})
    }));
  }

  function forgetPinnedCertificate() {
    if (!selectedHost) return;
    bridge.dispatch(createCommand('session.forgetHostPin', { hostId: selectedHost.id }));
    setConnectError(null);
  }

  function selectHost(hostId: string) {
    setSelectedHostId(hostId);
    setManualEntry(false);
    setFingerprintConfirmed(false);
  }

  const disabled = busy || !username.trim() || !userCode.trim()
    || Boolean(joiningHost && !selectedHost.known && !fingerprintConfirmed)
    || (showManualFields && (!serverIp.trim() || !validPort));

  return (
    <PageFrame>
      <PageHeader title={tunnel ? '通过 TCP 隧道加入' : (guest ? '加入局域网聊天室' : '连接远程服务器')} onBack={onBack} busy={busy} />
      <ConnectionStatus state={state} />
      <p className="text-body text-ink-2">
        {tunnel ? '填写外部隧道提供的主机和端口，并使用房主的公开证书。隧道令牌和私钥只保留在外部隧道工具中。' : (guest ? '自动发现局域网或同一虚拟局域网内的房主；IPv4 变化后会持续重新发现。手动连接仍可作为备用方式。' : '填写服务端所在电脑的 IPv4 地址和端口。')}
      </p>
      {tunnel && <section aria-label="tunnel-connection-guide" className="flex flex-col gap-1 rounded-md bg-bg px-4 py-3">
        <strong className="flex items-center gap-2 text-body font-medium"><ShieldCheck size={16} aria-hidden="true" className="text-accent-text" />安全边界</strong>
        <p className="text-small text-ink-2">LetsChat 只建立 TLS 聊天连接，不启动或配置隧道，也不会读取隧道令牌、私钥或配置文件。</p>
      </section>}
      {guest && (
        <section aria-label="lan-host-discovery" className="relative flex flex-col gap-3 overflow-hidden rounded-md bg-bg p-4">
          {discovery.scanning && <span aria-hidden="true" className="absolute inset-x-0 top-0 h-0.5 animate-[skeleton-pulse_1.2s_ease-in-out_infinite] bg-accent" />}
          <div className="flex items-center gap-3">
            <div className="flex min-w-0 flex-1 flex-col">
              <strong className="text-body font-medium">附近聊天室</strong>
              <small className="text-small text-ink-2">{discovery.scanning ? '正在搜索局域网和虚拟局域网聊天室…' : '自动发现同一局域网或虚拟局域网内的房主'}</small>
            </div>
            <Button variant="secondary" size="sm" aria-label="refresh-lan-hosts" disabled={busy}
              onClick={() => bridge.dispatch(createCommand('session.discoverLanHosts', {}))}>
              <RefreshCw size={16} aria-hidden="true" />刷新
            </Button>
          </div>
          {discovery.hosts.length === 0 ? (
            <p className="text-small text-ink-2">{discovery.scanning ? '正在等待房主广播…' : '未找到聊天室。请确认房主已启动，并且双方位于同一局域网或同一虚拟局域网。'}</p>
          ) : (
            <div className="flex flex-col gap-1">
              {discovery.hosts.map((host) => {
                const selected = selectedHostId === host.id && !manualEntry;
                return (
                  <button key={host.id} type="button" aria-label={`select-lan-host-${host.hostName}`} aria-pressed={selected}
                    onClick={() => selectHost(host.id)} disabled={busy}
                    className={cn('press flex cursor-pointer items-center gap-3 rounded-md px-3 py-2 text-left', selected ? 'bg-active font-medium text-ink' : 'hover:bg-hover')}>
                    <Server size={20} aria-hidden="true" className={selected ? 'text-ink' : 'text-accent-text'} />
                    <span className="flex min-w-0 flex-1 flex-col">
                      <strong className="truncate text-body font-medium">{host.hostName}</strong>
                      <small className={cn('num text-small', selected ? 'text-on-active-2' : 'text-ink-2')}>{host.serverIp}:{host.serverPort}</small>
                    </span>
                    <span className={cn('shrink-0 rounded-sm px-2 text-small', host.known ? 'bg-accent-soft text-accent-text' : 'bg-hover text-warning')}>{host.known ? '已信任' : '首次确认'}</span>
                  </button>
                );
              })}
            </div>
          )}
          {joiningHost && (
            <div className="flex flex-col gap-2 border-t border-divider pt-3 text-small text-ink-2">
              {selectedHost.certificateCode && (
                <p className="flex items-center gap-3"><KeyRound size={16} aria-hidden="true" className="shrink-0" />
                  <span>房主证书核对码</span>
                  <strong aria-label="房主证书核对码" className="tabular-nums text-[28px] font-semibold tracking-[0.2em] text-ink">{selectedHost.certificateCode}</strong>
                </p>
              )}
              <p className="flex items-start gap-2"><KeyRound size={16} aria-hidden="true" className="mt-0.5 shrink-0" /><span>房主证书指纹<span className="num block break-all">{selectedHost.fingerprintSha256}</span></span></p>
              {selectedHostMissing && (
                <p role="status" className="flex items-start gap-2 text-warning"><RefreshCw size={14} aria-hidden="true" className="mt-0.5 shrink-0 animate-[spin_2s_linear_infinite]" /><span>暂时没有收到房主广播，正在重新搜索；核对中的选择会保留片刻。</span></p>
              )}
              {!selectedHost.known && <label className="flex cursor-pointer items-start gap-2 text-ink">
                <input type="checkbox" className="mt-0.5 size-4 accent-[var(--accent)]" checked={fingerprintConfirmed}
                  onChange={(event) => {
                    setFingerprintConfirmed(event.target.checked);
                    if (event.target.checked && joinCode.length === joinCodeLength) connect(joinCode, true);
                  }} disabled={busy} />
                {selectedHost.certificateCode
                  ? `我已核对房主屏幕上的证书核对码 ${selectedHost.certificateCode}，与上面一致`
                  : '我已通过可信渠道核对房主名称和上述指纹'}
              </label>}
            </div>
          )}
        </section>
      )}
      {joiningHost && (
        <button type="button" onClick={() => setManualEntry(true)} disabled={busy}
          className="press self-start cursor-pointer text-small text-accent-text hover:underline">改用手动连接</button>
      )}
      <div className="grid gap-3 min-[560px]:grid-cols-2">
        {showManualFields && <>
          <Field id="server-ip" label={tunnel ? '隧道地址' : '服务器 IP'} placeholder={tunnel ? '例如 frp-bus.com' : '例如 192.168.1.10'} value={serverIp} onChange={(event) => setServerIp(event.target.value)} />
          <Field id="server-port" label="端口" inputMode="numeric" placeholder="例如 8888" hint="1–65535" value={serverPort} onChange={(event) => setServerPort(event.target.value)} />
        </>}
        <Field id="username" label="用户名" placeholder="例如 Bob" value={username} onChange={(event) => setUsername(event.target.value)} />
        <Field id="user-code" label="用户代码" placeholder="例如 B001" value={userCode} onChange={(event) => setUserCode(event.target.value)} />
        {showManualFields && <div className="flex flex-wrap items-center gap-2 min-[560px]:col-span-2">
          <Button variant="secondary" onClick={chooseCertificate} disabled={busy}>选择公开证书</Button>
          {certificateName && <>
            <span className="min-w-0 max-w-full truncate text-small text-ink-2" title={certificateName}>{certificateName}</span>
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => setCaFile('')}>移除证书</Button>
          </>}
          {certificateError && <p role="alert" className="w-full text-small text-danger-text">{certificateError}</p>}
        </div>}
      </div>
      <section aria-label="join-code" className="flex flex-col items-center gap-2 rounded-md bg-bg p-4">
        <strong className="text-body font-medium">输入房主给你的入房码</strong>
        <JoinCodeInput value={joinCode} onChange={setJoinCode} onComplete={(code) => connect(code)} disabled={busy || locked} shakeToken={shakeToken} />
        {locked ? (
          <p role="status" className="text-small text-warning">错误次数过多，{lockLeft} 秒后可重试</p>
        ) : failed && attemptsLeft !== undefined && attemptsLeft > 0 ? (
          <p role="status" className="text-small text-warning">入房码不对，还可以再试 {attemptsLeft} 次</p>
        ) : (
          <small className="text-small text-ink-2">没有入房码时，可以直接加入并等房主批准。</small>
        )}
      </section>
      {connectError && (connectError.code === 'certificate_changed' ? (
        <div role="alert" className="flex flex-col gap-2 rounded-md border border-danger-text bg-hover p-3 text-small text-danger-text">
          <strong className="text-body">房主的证书变了，已拦截连接</strong>
          <p>{connectError.message}</p>
          {selectedHost && <Button variant="danger-outline" size="sm" className="self-start" onClick={forgetPinnedCertificate}>移除旧记录</Button>}
        </div>
      ) : <p role="alert" className="text-small text-danger-text">{connectError.message}</p>)}
      <div className="flex justify-end gap-2 pt-2">
        <Button variant="ghost" onClick={onBack} disabled={busy}>返回</Button>
        <Button variant="primary" aria-label={joiningHost ? 'one-click-join' : 'connect-session'} onClick={() => connect()} disabled={disabled || locked}>
          {busy && <Loader2 size={16} aria-hidden="true" className="animate-[spin_0.8s_linear_infinite]" />}
          {busy ? '连接中…' : (joiningHost ? '确认并加入' : '连接')}
        </Button>
      </div>
    </PageFrame>
  );
}

const HOST_STEPS = ['启动本地服务', '校验证书', '进入大厅'] as const;

function resolveHostStepIndex(statusText: string): number {
  if (statusText.includes('进入大厅')) return 2;
  if (statusText.includes('校验证书') || statusText.includes('TLS')) return 1;
  return 0;
}

export function LocalHostPage({ bridge, state, onBack, onJoinGuest, hostAvailable = true, hostUnavailableReason = '' }: {
  bridge: ChatBridgeClient;
  state: BridgeState;
  onBack: () => void;
  onJoinGuest?: () => void;
  hostAvailable?: boolean;
  hostUnavailableReason?: string;
}) {
  const [username, setUsername] = useState('Alice');
  const [userCode, setUserCode] = useState('A001');
  const [password, setPassword] = useState('');
  const [startError, setStartError] = useState('');
  const pendingRequest = useRef('');
  const busy = state.connection.phase === 'connecting' || state.connection.phase === 'reconnecting';
  const activeStep = resolveHostStepIndex(state.connection.statusText);

  useEffect(() => bridge.subscribeCommandResult((result) => {
    if (result.id !== pendingRequest.current) return;
    pendingRequest.current = '';
    if (!result.ok) setStartError(result.error?.message ?? '无法启动本地聊天室');
  }), [bridge]);

  function startHost() {
    if (!hostAvailable || busy || pendingRequest.current) return;
    setStartError('');
    const command = createCommand('session.connectLocalHost', { username: username.trim(), userCode: userCode.trim(), password });
    pendingRequest.current = command.id;
    bridge.dispatch(command);
  }

  return (
    <PageFrame>
      <PageHeader title="创建本地聊天室" onBack={onBack} busy={busy} />
      {!hostAvailable && (
        <div role="alert" className="flex flex-col gap-2 rounded-md border border-divider bg-bg px-3.5 py-3 text-small text-warning">
          <p>{hostUnavailableReason || '当前环境无法启动本地房主服务，但仍可正常加入局域网或登录在线账号。'}</p>
          {onJoinGuest && (
            <Button variant="secondary" size="sm" className="self-start" onClick={onJoinGuest}>改用加入局域网聊天室</Button>
          )}
        </div>
      )}
      {busy && (
        <ol aria-label="本地服务启动步骤" className="flex flex-wrap items-center gap-2 rounded-md border border-divider bg-bg px-3.5 py-2.5 text-small">
          {HOST_STEPS.map((label, index) => {
            const done = index < activeStep;
            const current = index === activeStep;
            return (
              <li key={label} aria-current={current ? 'step' : undefined} className="flex items-center gap-1.5">
                {index > 0 && <span aria-hidden="true" className="text-ink-3">→</span>}
                <span className={cn(
                  'inline-flex items-center gap-1 rounded-full px-2 py-0.5',
                  done && 'bg-accent-soft text-accent-text',
                  current && 'bg-active font-medium text-ink',
                  !done && !current && 'text-ink-3'
                )}>
                  {done ? <Check size={12} aria-hidden="true" /> : current ? <Loader2 size={12} aria-hidden="true" className="animate-[spin_0.8s_linear_infinite]" /> : null}
                  {label}
                </span>
              </li>
            );
          })}
        </ol>
      )}
      <form className="flex flex-col gap-4" onSubmit={(event) => { event.preventDefault(); startHost(); }}>
        <div className="grid gap-3 min-[560px]:grid-cols-2">
          <Field id="host-username" name="username" label="用户名" autoComplete="username" placeholder="例如 Alice" required disabled={!hostAvailable || busy} value={username} onChange={(event) => setUsername(event.target.value)} />
          <Field id="host-user-code" name="userCode" label="用户代码" placeholder="例如 A001" required disabled={!hostAvailable || busy} value={userCode} onChange={(event) => setUserCode(event.target.value)} />
        </div>
        <Field id="host-password" name="password" label="密码" type="password" autoComplete="current-password" placeholder="输入房主密码" hint="用于验证房主身份并启动本地服务。" required disabled={!hostAvailable || busy} value={password} onChange={(event) => setPassword(event.target.value)} />
        {startError ? <p role="alert" className="text-small text-danger-text">{startError}</p> : (busy || state.connection.lastError) && <ConnectionStatus state={state} />}
        <div className="flex justify-end pt-2">
          <Button type="submit" variant="primary" aria-label="start-local-host" disabled={!hostAvailable || busy}>
            {busy && <Loader2 size={16} aria-hidden="true" className="animate-[spin_0.8s_linear_infinite]" />}
            {busy ? '启动中…' : '启动并连接'}
          </Button>
        </div>
      </form>
    </PageFrame>
  );
}
