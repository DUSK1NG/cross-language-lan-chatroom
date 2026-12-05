import { Tabs, TabsList, TabsTrigger } from '../ui/tabs';

import type { ConversationFilter } from './conversations';

const tabs: { value: ConversationFilter; label: string }[] = [
  { value: 'all', label: '全部' },
  { value: 'rooms', label: '群聊' },
  { value: 'direct', label: '私聊' }
];

/** 会话筛选的选中底板跟随当前标签。 */
export function FilterTabs({ value, onValueChange, counts }: { value: ConversationFilter; onValueChange: (value: ConversationFilter) => void; counts?: Partial<Record<ConversationFilter, number>> }) {
  return (
    <Tabs value={value} onValueChange={(next) => onValueChange(next as ConversationFilter)}>
      <TabsList aria-label="会话筛选" className="conversation-filter relative isolate mx-3 mb-2 grid grid-cols-3 gap-1">
        {tabs.map((tab) => {
          const count = counts?.[tab.value];
          return (
            <TabsTrigger key={tab.value} value={tab.value}
              className="press flex h-7 cursor-pointer items-center justify-center gap-1 rounded-md text-small font-medium text-ink-3 hover:bg-hover hover:text-ink aria-selected:font-semibold aria-selected:text-ink">
              {tab.label}
              {count ? <span className="num text-small text-ink-3">{count}</span> : null}
            </TabsTrigger>
          );
        })}
      </TabsList>
    </Tabs>
  );
}
