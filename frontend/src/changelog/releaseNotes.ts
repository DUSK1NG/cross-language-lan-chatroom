// 发行版说明与 Cargo.toml 的桌面版本同步。
export type ReleaseSectionKind = 'new' | 'improved' | 'fixed';

export type ReleaseNotes = {
  version: string;
  codename: string;
  date: string;
  headline: string;
  summary: string;
  sections: { kind: ReleaseSectionKind; title: string; items: { title: string; detail: string }[] }[];
};

export const currentRelease: ReleaseNotes = {
  version: '1.4.3',
  codename: '账号人格版',
  date: '2026-12-01',
  headline: 'LAN Chat 1.4.3',
  summary: '机器人人格可以保存到在线账号，由 AstrBot 插件定时写入 AstrBot。',
  sections: [
    {
      kind: 'new',
      title: '新增',
      items: [
        { title: '账号人格', detail: '「设置 → 机器人」新增「账号人格」：人格编号、授权读取它的机器人账号、系统提示词和自定义出错回复保存在在线账号里，服务器加密存放。其他设备先改过时，保存会提示重新读取。' },
        { title: 'AstrBot 自动同步人格', detail: 'AstrBot 插件定时拉取授权给本机器人账号的人格，写入每个账号单独的人格文件夹，不改写文件夹以外的同名人格。服务器配置了机器人密钥文件才提供这项功能。' }
      ]
    }
  ]
};

const SEEN_KEY = 'lan-chat.releaseSeen';

export function hasSeenRelease(version = currentRelease.version): boolean {
  return window.localStorage.getItem(SEEN_KEY) === version;
}

export function markReleaseSeen(version = currentRelease.version) {
  window.localStorage.setItem(SEEN_KEY, version);
}
