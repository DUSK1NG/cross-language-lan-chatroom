import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';

import type { ChatBridgeClient } from '../bridge/types';

/** The host registers dropped paths itself and only hands the page a single-use id. */
type Drop = { dropId: string; position: { x: number; y: number } };
type Runtime = {
  OnFileDrop(callback: (x: number, y: number, dropId: string) => void, useDropTarget: boolean): void;
  OnFileDropOff(): void;
  BrowserOpenURL(url: string): void;
};

declare global {
  interface Window {
    runtime?: Runtime;
  }
}

export function installDesktopRuntime(): void {
  let drop: Promise<UnlistenFn> | undefined;
  const stop = () => {
    const subscription = drop;
    drop = undefined;
    void subscription?.then((unlisten) => unlisten());
  };
  window.runtime = {
    OnFileDrop: (callback, useDropTarget) => {
      stop();
      const active = listen<Drop>('chat:drop', ({ payload }) => {
        if (drop !== active) return;
        const { x, y } = payload.position;
        const scale = window.devicePixelRatio;
        const target = document.elementFromPoint(x / scale, y / scale);
        if (!useDropTarget || target?.closest('[data-file-drop]')) callback(x, y, payload.dropId);
      });
      drop = active;
    },
    OnFileDropOff: stop,
    BrowserOpenURL: (url) => { void invoke('chat_open_url', { url }); }
  };
}

export type DesktopUpdate = {
  version: string;
  notes: string | null;
  date: string | null;
  size: number;
  installed: boolean;
  portableUrl: string;
  /** Where this update was found: "github" or "mirror". */
  source?: 'github' | 'mirror';
};

export function desktopUpdateRuntime() {
  if (!isTauri()) return undefined;
  return {
    check: (source: 'github' | 'mirror') => invoke<DesktopUpdate | null>('check_desktop_update', { source }),
    download: (version: string) => invoke<void>('download_desktop_update', { version }),
    install: (version: string) => invoke<void>('install_desktop_update', { version }),
    progress: (update: (received: number) => void) => listen<number>('desktop-update:progress', ({ payload }) => update(payload)),
    openZip: (url: string) => invoke<void>('chat_open_url', { url })
  };
}

export function astrbotSettings<T>(
  endpoint: string, token: string, resource: string, operation: string, id: string, fields: Record<string, string>
): Promise<T> {
  if (!isTauri()) return Promise.reject(new Error('桌面服务未连接'));
  return invoke<T>('astrbot_settings', { endpoint, token, resource, operation, id, fields });
}

export type RuntimeBridgeResolution = {
  bridge?: ChatBridgeClient;
  error?: string;
};

export async function resolveRuntimeBridge(options: {
  hasTransport: boolean;
  isDevelopment: boolean;
  createBridge(): Promise<ChatBridgeClient>;
  createPreviewBridge(): ChatBridgeClient;
}): Promise<RuntimeBridgeResolution> {
  if (!options.hasTransport) {
    return options.isDevelopment
      ? { bridge: options.createPreviewBridge() }
      : { error: '桌面服务未连接' };
  }

  try {
    return { bridge: await options.createBridge() };
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    return options.isDevelopment
      ? { bridge: options.createPreviewBridge() }
      : { error: message || 'Unable to connect to ChatBridge' };
  }
}
