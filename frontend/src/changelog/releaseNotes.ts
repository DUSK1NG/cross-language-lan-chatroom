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
  version: '1.4.2',
  codename: '安全加固版',
  date: '2026-12-01',
  headline: 'LAN Chat 1.4.2',
  summary: '按安全审查结果整改服务端、桌面端、Android 端和发布流程，并加入可选的气泡入场动效与 Android 界面改进。',
  sections: [
    {
      kind: 'new',
      title: '新增',
      items: [
        { title: '气泡入场动效可选', detail: '设置里可以选择新消息气泡的入场动效，Android 自己发出的气泡在服务器回传后仍保留动画。' },
        { title: 'Android 通知与传输', detail: '通知以对方名字命名，Android 13 以下复制后会提示，文件传输可以取消。' }
      ]
    },
    {
      kind: 'improved',
      title: '改进',
      items: [
        { title: '更新校验更严格', detail: '更新安装包附带带签名的发布声明，声明有 180 天有效期，客户端会拒绝降级到更旧的版本。' },
        { title: 'Android 退出登录清除本地数据', detail: '退出登录时清除本机保存的账号数据，并收紧了客户端的若干安全细节。' }
      ]
    },
    {
      kind: 'fixed',
      title: '修复',
      items: [
        { title: '服务端限额', detail: '局域网版限制审批前的设备检查、私信历史和附件存储；在线版限制每个账号的推送令牌数量，并在登录来源表占满时按网段归并新来源。' },
        { title: '消息 ID 与撤回', detail: '服务端不再接受已被其他发送者使用的消息 ID，撤回只认原发送者；Android 同样按发送者匹配撤回。' },
        { title: '群加密帧归属', detail: '群加密控制帧绑定到发送者所在的房间并限制存量，密钥包与发送者身份绑定到账号。' },
        { title: '桌面拖入文件', detail: '拖入的文件由 Rust 端登记，前端不再传递文件路径。' }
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
