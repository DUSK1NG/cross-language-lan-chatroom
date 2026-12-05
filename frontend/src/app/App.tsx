import { useCallback, useEffect, useLayoutEffect, useState } from 'react';
import { MotionConfig } from 'framer-motion';

import { createCommand } from '../bridge/chatBridge';
import type { ChatBridgeClient } from '../bridge/types';
import { useBridgeState } from '../state/useBridgeState';
import { WorkspacePage } from './WorkspacePage';
import { SettingsPage } from './SettingsPage';
import { LanModePage, LocalHostPage, ModeSelectionPage, OnlineAccountPage, RemoteConnectionPage, type ConnectionMode } from './ConnectPages';
import { useFrameTelemetry } from '../performance/useFrameTelemetry';
import { useAppearanceAttributes, useAppSettings, useResolvedEffects, useResolvedTheme } from '../state/appSettings';
import { setMotionScale } from '../lib/motion';
import { useInputMotion } from '../lib/inputMotion';
import { TooltipProvider } from '../components/ui/tooltip';
import { Toaster, toast } from '../components/ui/toast';
import { ReleaseNotesCard } from '../changelog/ReleaseNotesCard';
import { currentRelease, hasSeenRelease, markReleaseSeen } from '../changelog/releaseNotes';
import '../styles/global.css';

type AppProps = { bridge: ChatBridgeClient };
type AppPage = 'mode' | 'online' | 'lan' | 'connect' | 'host' | 'workspace' | 'settings';
const LAST_MODE_KEY = 'letschat.lastMode';

function readLastMode(): 'online' | 'lan' | null {
  try {
    const saved = localStorage.getItem(LAST_MODE_KEY);
    return saved === 'online' || saved === 'lan' ? saved : null;
  } catch {
    return null;
  }
}

function saveLastMode(mode: 'online' | 'lan') {
  try {
    localStorage.setItem(LAST_MODE_KEY, mode);
  } catch {
    // Ignore storage quota or private-mode restrictions.
  }
}

export function App({ bridge }: AppProps) {
  const state = useBridgeState(bridge);
  useFrameTelemetry(bridge);
  const settings = useAppSettings();
  const theme = useResolvedTheme(settings.theme);
  useAppearanceAttributes(settings);
  const [lastMode, setLastMode] = useState<'online' | 'lan' | null>(() => readLastMode());
  const [page, setPage] = useState<AppPage>(() => {
    if (state.navigation.page !== 'mode') return state.navigation.page;
    const saved = readLastMode();
    return saved ?? 'mode';
  });
  const [connectionMode, setConnectionMode] = useState<ConnectionMode>('remote');
  // Drafts live above the workspace so opening settings (or any other page) keeps the text.
  const [drafts, setDrafts] = useState<Record<string, string>>({});
  const changeDraft = useCallback((key: string, value: string) => {
    setDrafts((current) => {
      if (value.trim()) return { ...current, [key]: value };
      const next = { ...current };
      delete next[key];
      return next;
    });
  }, []);
  const hostAvailable = state.hostDefaults?.available !== false;
  const hostUnavailableReason = state.hostDefaults?.reason || state.hostDefaults?.unavailableReason || '此安装包不包含本地服务端';

  const effectiveEffects = useResolvedEffects(settings.motionPreference, state.performance?.effectsEnabled !== false);
  useInputMotion(effectiveEffects && settings.newText === 'fade', effectiveEffects && settings.caretMotion);
  const [releaseOpen, setReleaseOpen] = useState(false);
  const closeRelease = useCallback(() => setReleaseOpen(false), []);

  useEffect(() => bridge.subscribeBridgeError((error) => {
    toast.error(error.message);
  }), [bridge]);

  useEffect(() => bridge.subscribePresence((message) => {
    toast(message);
  }), [bridge]);

  // First launch of a new version: a non-blocking toast offers the release notes instead of a modal.
  useEffect(() => {
    if (hasSeenRelease()) return;
    markReleaseSeen();
    toast(`已更新到 LetsChat ${currentRelease.version}`, {
      id: `release-${currentRelease.version}`, description: currentRelease.headline, duration: 8000,
      action: { label: '查看', onClick: () => setReleaseOpen(true) }
    });
  }, []);

  useLayoutEffect(() => {
    document.documentElement.dataset.effects = effectiveEffects ? 'on' : 'off';
    setMotionScale(state.performance?.animationDurationScale);
  }, [effectiveEffects, state.performance?.animationDurationScale]);

  const enterOnline = useCallback(() => {
    setLastMode('online');
    saveLastMode('online');
    bridge.dispatch(createCommand('session.setMode', { mode: 'online' }));
    setPage('online');
  }, [bridge]);

  const enterLan = useCallback(() => {
    setLastMode('lan');
    saveLastMode('lan');
    bridge.dispatch(createCommand('session.setMode', { mode: 'lan' }));
    setPage('lan');
  }, [bridge]);

  const openModeHub = useCallback(() => {
    if (state.connection.phase === 'connected' || state.connection.phase === 'reconnecting') {
      bridge.dispatch(createCommand('session.disconnect', {}));
    }
    setPage('mode');
  }, [bridge, state.connection.phase]);

  // A freshly connected session opens the workspace, unless the user is in settings.
  const [phase, setPhase] = useState<string | null>(null);
  if (phase !== state.connection.phase) {
    setPhase(state.connection.phase);
    if (state.connection.phase === 'connected' && page !== 'settings') {
      const activeMode = state.edition === 'lan' ? 'lan' : 'online';
      setLastMode(activeMode);
      saveLastMode(activeMode);
      setPage('workspace');
    }
  }

  let content;
  let view = page;
  if (page === 'online') {
    content = <OnlineAccountPage bridge={bridge} state={state} onBack={() => setPage('mode')} onSwitchLan={enterLan} />;
  } else if (page === 'lan') {
    content = (
      <LanModePage
        onBack={() => setPage('mode')}
        onSwitchOnline={enterOnline}
        onLocalHost={() => setPage('host')}
        onGuest={() => { setConnectionMode('guest'); setPage('connect'); }}
        hostAvailable={hostAvailable}
        hostUnavailableReason={hostUnavailableReason}
      />
    );
  } else if (page === 'connect') {
    content = <RemoteConnectionPage bridge={bridge} state={state} mode={connectionMode}
      onBack={() => setPage(connectionMode === 'guest' ? 'lan' : 'mode')} />;
  } else if (page === 'host') {
    content = <LocalHostPage bridge={bridge} state={state} onBack={() => setPage('lan')}
      onJoinGuest={() => { setConnectionMode('guest'); setPage('connect'); }}
      hostAvailable={hostAvailable} hostUnavailableReason={hostUnavailableReason} />;
  } else if (page === 'settings') {
    content = <SettingsPage bridge={bridge} state={state} onBack={() => setPage('workspace')} onShowReleaseNotes={() => setReleaseOpen(true)} />;
  } else if (page === 'workspace' && (state.connection.phase === 'connected' || state.connection.phase === 'reconnecting')) {
    content = <WorkspacePage bridge={bridge} state={state} theme={theme} drafts={drafts} onDraftChange={changeDraft}
      onSettings={() => setPage('settings')} onReconnect={openModeHub}
      onSwitchMode={(target) => {
        if (target === 'online') enterOnline();
        else if (target === 'lan') enterLan();
        else openModeHub();
      }} />;
  } else {
    view = 'mode';
    content = (
      <ModeSelectionPage
        onOnline={enterOnline}
        onLan={enterLan}
        onRemote={() => {
          bridge.dispatch(createCommand('session.setMode', { mode: 'lan' }));
          setConnectionMode('remote');
          setPage('connect');
        }}
        onTunnel={() => {
          bridge.dispatch(createCommand('session.setMode', { mode: 'lan' }));
          setConnectionMode('tunnel');
          setPage('connect');
        }}
        lastMode={lastMode}
      />
    );
  }

  return (
    <MotionConfig reducedMotion={effectiveEffects ? 'never' : 'always'}>
      <TooltipProvider>
        <div className="app-atmosphere h-full w-full">
          <div key={view} className="view-enter h-full w-full">{content}</div>
        </div>
        <ReleaseNotesCard open={releaseOpen} onClose={closeRelease} />
        <Toaster />
      </TooltipProvider>
    </MotionConfig>
  );
}
