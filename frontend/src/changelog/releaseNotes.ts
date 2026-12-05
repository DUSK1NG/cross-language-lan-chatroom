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
  version: '2.0.0',
  codename: 'LetsChat 全新启程',
  date: '2026-12-05',
  headline: 'LetsChat 2.0.0',
  summary: '原在线版正式更名为 LetsChat 并启用全新 LChat 图标，带来群聊与私聊默认端到端加密、恢复码备份、文件传输助手、手机端局域网模式与账号专属多机器人平台。',
  sections: [
    {
      kind: 'new',
      title: '新增',
      items: [
        { title: '正式更名 LetsChat 与全新 LChat 图标', detail: '在线版更名为 LetsChat，全端换上全新矢量 LChat 图标。从旧版直接升级会自动保留并平滑迁移原有聊天记录、登录凭据与本地钥匙，无需重新配置。' },
        { title: '群聊与私聊默认端到端加密 + 聊天记录恢复码', detail: '群聊、局域网房间和好友私聊文字默认端到端加密，服务器和房主都无法查看聊天内容；可在设置里开启「聊天记录恢复码」云端加密备份，换机重装输一次恢复码就能找回历史记录。' },
        { title: '我的设备 · 文件传输助手', detail: '会话列表顶部新增「我的设备 · 文件传输助手」，电脑和手机登录同一账号即可加密互传文字和文件，支持在设置里按需开启「本账号常用设备免确认直收」。' },
        { title: '手机端支持局域网模式', detail: 'Android 端现已同时支持在线账号与局域网聊天室，扫码、粘贴邀请链接或输入 4 位入房码并核对 4 位校验码即可直接加入，和电脑端互联互通。' },
        { title: '个人多机器人管理与开放平台', detail: '每个在线账号可在「设置 → 机器人」创建多个专属机器人并按需勾选权限开关；对话界面支持流式回答、可折叠思考过程、随时停止生成、确认操作卡片与「仅你可见」回复，同时兼容 AstrBot 与 DSH 接入。' }
      ]
    },
    {
      kind: 'improved',
      title: '优化',
      items: [
        { title: '更顺手的日常聊天手感', detail: '支持中文房间名、成员搜索点选、右键房间免打扰（仅 @我 提醒）、未读分割线、多行引用回复、断网暂存自动补发、Ctrl+V 直接粘贴图片与 Ctrl+K 快速搜索会话。' },
        { title: '官方源与国内镜像双源更新', detail: '更新器同时支持 GitHub 官方源与国内加速镜像源，下载前后都会核对签名与文件校验码。' }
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
