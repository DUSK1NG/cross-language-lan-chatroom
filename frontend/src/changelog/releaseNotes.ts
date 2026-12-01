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
        { title: '气泡动画新增三种', detail: '消息气泡动画新增弹出、变形、上浮三种；Android 设置里也可以选择气泡动画。Android 自己发出的气泡在服务器回传后仍保留动画。' },
        { title: 'Android 通知与传输', detail: '通知以对方名字命名，Android 13 以下复制后会提示，文件传输可以取消。' },
        { title: 'Android 隐私模式', detail: 'Android 设置新增「隐私模式」，开启后禁止截屏。' }
      ]
    },
    {
      kind: 'improved',
      title: '改进',
      items: [
        { title: '更新校验更严格', detail: '桌面端检查更新时核对带签名的版本信息，不会更新到更旧的版本；静默更新时安装器也拒绝降级。这一条从 1.4.2 起生效，1.4.1 升级到 1.4.2 时仍走旧检查。' },
        { title: 'Android 退出登录清理', detail: 'Android 退出登录时删除本账号未发送的消息、草稿和未读标记，以及缓存的聊天图片和传输临时文件；有未发送消息时会先确认。' },
        { title: 'AstrBot 地址只接受 https', detail: 'AstrBot 模型 API 地址只接受 https，原来填 http 的用户保存时会报错。' }
      ]
    },
    {
      kind: 'fixed',
      title: '修复',
      items: [
        { title: '局域网版审批前限额', detail: '局域网版限制审批前的设备检查次数和附件占用的存储空间。' },
        { title: '未绑定设备只见登录后的私信', detail: '未绑定设备的客户端只能看到登录之后的私信，看不到登录前的私信和离线私信。' },
        { title: '在线版限额', detail: '在线版限制每个账号的推送令牌数量，并在登录来源表占满时按网段归并新来源。' },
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
