import { cleanup, fireEvent, render, screen, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';

const api = vi.hoisted(() => ({
  check: vi.fn(),
  download: vi.fn(),
  install: vi.fn(),
  progress: vi.fn(),
  openZip: vi.fn()
}));
vi.mock('./runtimeBridge', () => ({ desktopUpdateRuntime: () => api }));

import { DesktopUpdatePanel } from './DesktopUpdatePanel';
import type { DesktopUpdate } from './runtimeBridge';

const found = (patch: Partial<DesktopUpdate> = {}): DesktopUpdate => ({
  version: '1.5.0', notes: '新增入房码，更新也能走国内镜像。', date: '2026-12-03T00:00:00Z',
  size: 3 * 1048576, installed: true, portableUrl: 'https://example.test/LANChat.zip', source: 'github', ...patch
});

describe('DesktopUpdatePanel', () => {
  beforeEach(() => {
    localStorage.clear();
    api.check.mockReset();
    api.download.mockReset().mockResolvedValue(undefined);
    api.install.mockReset().mockResolvedValue(undefined);
    api.openZip.mockReset().mockResolvedValue(undefined);
    api.progress.mockReset().mockResolvedValue(() => undefined);
  });
  afterEach(cleanup);

  it('checks the official source by default', async () => {
    api.check.mockResolvedValue(null);
    render(<DesktopUpdatePanel edition="lan" />);

    expect(screen.getByRole('radio', { name: 'GitHub 官方源' })).toBeChecked();
    fireEvent.click(screen.getByRole('button', { name: '检查更新' }));

    await waitFor(() => expect(screen.getByRole('status')).toHaveTextContent('已是最新版本'));
    expect(api.check).toHaveBeenCalledWith('github');
  });

  it('remembers a switch to the mirror and uses it for the next check', async () => {
    api.check.mockResolvedValue(null);
    const { unmount } = render(<DesktopUpdatePanel edition="lan" />);
    fireEvent.click(screen.getByRole('radio', { name: '国内镜像源' }));
    fireEvent.click(screen.getByRole('button', { name: '检查更新' }));
    await waitFor(() => expect(api.check).toHaveBeenCalledWith('mirror'));
    unmount();

    render(<DesktopUpdatePanel edition="lan" />);
    expect(screen.getByRole('radio', { name: '国内镜像源' })).toBeChecked();
  });

  it('shows the release notes in plain words and where the update comes from', async () => {
    api.check.mockResolvedValue(found({ source: 'mirror' }));
    render(<DesktopUpdatePanel edition="lan" />);
    fireEvent.click(screen.getByRole('button', { name: '检查更新' }));

    expect(await screen.findByText('可更新至 1.5.0 · 3.0 MiB')).toBeInTheDocument();
    expect(screen.getByRole('heading', { name: '更新说明' })).toBeInTheDocument();
    expect(screen.getByText('新增入房码，更新也能走国内镜像。')).toBeInTheDocument();
    expect(screen.getByText('来源：国内镜像源')).toBeInTheDocument();
    expect(screen.getByText(/下载后都会用内置公钥验签/)).toBeInTheDocument();
  });

  it('reports a failed check, such as a bad signature, and keeps the update hidden', async () => {
    api.check.mockRejectedValue('更新声明签名密钥不匹配');
    render(<DesktopUpdatePanel edition="lan" />);
    fireEvent.click(screen.getByRole('button', { name: '检查更新' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('更新声明签名密钥不匹配');
    expect(screen.queryByText(/可更新至/)).not.toBeInTheDocument();
    expect(screen.getByRole('button', { name: '检查更新' })).toBeEnabled();
  });

  it('says the installer passed the signature check once it is downloaded', async () => {
    api.check.mockResolvedValue(found());
    render(<DesktopUpdatePanel edition="lan" />);
    fireEvent.click(screen.getByRole('button', { name: '检查更新' }));
    fireEvent.click(await screen.findByRole('button', { name: '下载安装包' }));

    await waitFor(() => expect(screen.getByText('安装包已通过签名校验')).toBeInTheDocument());
    expect(api.download).toHaveBeenCalledWith('1.5.0');
    expect(screen.getByRole('button', { name: '安装更新' })).toBeEnabled();
  });

  it('shows a download failure, such as a failed signature, without offering to install', async () => {
    api.check.mockResolvedValue(found());
    api.download.mockRejectedValue('签名验证失败');
    render(<DesktopUpdatePanel edition="lan" />);
    fireEvent.click(screen.getByRole('button', { name: '检查更新' }));
    fireEvent.click(await screen.findByRole('button', { name: '下载安装包' }));

    expect(await screen.findByRole('alert')).toHaveTextContent('签名验证失败');
    expect(screen.queryByRole('button', { name: '安装更新' })).not.toBeInTheDocument();
    expect(screen.queryByText('安装包已通过签名校验')).not.toBeInTheDocument();
  });

  it('offers the portable ZIP instead of an installer for a portable copy', async () => {
    api.check.mockResolvedValue(found({ installed: false }));
    render(<DesktopUpdatePanel edition="lan" />);
    fireEvent.click(screen.getByRole('button', { name: '检查更新' }));
    fireEvent.click(await screen.findByRole('button', { name: '下载新版便携 ZIP' }));

    expect(api.openZip).toHaveBeenCalledWith('https://example.test/LANChat.zip');
  });
});
