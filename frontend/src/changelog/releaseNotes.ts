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
  version: '2.0.1',
  codename: '双模合一 · 动效回归',
  date: '2026-12-05',
  headline: 'LetsChat 2.0.1',
  summary: '修复 Android 2.0.0 登录后闪退，桌面端在线与局域网正式合二为一，全端安装包统一更名为 LetsChat，恢复包含光标追随在内的全套动效并补强日常手感。',
  sections: [
    {
      kind: 'fixed',
      title: '修复',
      items: [
        { title: '修复 Android 2.0.0 登录闪退', detail: '修复 Android 客户端在同步私信联系人或查询好友时，遇到旧版服务端未下发 is_bot 字段触发空指针闪退的问题。' },
        { title: '恢复全套动效（含输入光标追随）', detail: '在设置页新增「动效偏好」（跟随系统 / 始终开启 / 关闭）三档控制，切到「始终开启」时不再被系统减弱动画全局锁死；完整恢复输入光标追随、新字淡入、气泡入场与平滑滚底动效。' },
        { title: '气泡工具栏防点空与弱网补发更稳定', detail: '为消息气泡悬停工具栏加入 150ms 离场宽限时间与指针桥接；修复服务器抢先回推消息时的重复气泡，以及断线重连后暂存消息长时间卡在「发送中」的问题。' }
      ]
    },
    {
      kind: 'new',
      title: '新增',
      items: [
        { title: '桌面端在线与局域网双版合一', detail: '单个桌面客户端同时内置在线账号与局域网聊天（房主/成员/远程/隧道）能力，首屏提供渐进式双入口并在侧栏显示当前模式胶囊，随时切换互不污染；首次启动自动从旧在线与旧局域网目录无损合并聊天记录与房主证书。' },
        { title: '全端安装包统一更名为 LetsChat', detail: 'Windows 安装器、便携包与 Android 安装包统一更名为 LetsChat-Setup-x64.exe、LetsChat-Windows-x64.zip 与 LetsChat-Android-arm64.apk，保留原应用标识实现原地覆盖升级不丢数据。' }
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
