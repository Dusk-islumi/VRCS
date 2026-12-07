import type { ConversationSummary } from "../../conversations/conversations.ts";

export type ConversationTimeBucketKey =
  | "pinned"
  | "today"
  | "last7Days"
  | "last30Days"
  | "older";

export interface ConversationTimeGroup {
  key: ConversationTimeBucketKey;
  items: ConversationSummary[];
}

function localDayStartMs(date: Date): number {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

/**
 * 将对话按置顶 + 本地时间区间分组：
 * 置顶 / 今天 / 7 天内 / 30 天内 / 更早。
 * 正在进行的活跃会话优先排在所属分组最前面；空分组不输出。
 */
export function groupConversationsByTime(
  conversations: ConversationSummary[],
  activeId?: string,
  now: Date = new Date(),
  pinnedIds?: ReadonlySet<string>,
): ConversationTimeGroup[] {
  const todayStart = localDayStartMs(now);
  const msPerDay = 24 * 60 * 60 * 1000;
  const last7Start = todayStart - 6 * msPerDay;
  const last30Start = todayStart - 29 * msPerDay;

  const buckets: Record<ConversationTimeBucketKey, ConversationSummary[]> = {
    pinned: [],
    today: [],
    last7Days: [],
    last30Days: [],
    older: [],
  };

  for (const conversation of conversations) {
    const isActive = conversation.id === activeId || conversation.active;
    if (pinnedIds?.has(conversation.id)) {
      if (isActive) {
        buckets.pinned.unshift(conversation);
      } else {
        buckets.pinned.push(conversation);
      }
      continue;
    }
    if (isActive) {
      buckets.today.unshift(conversation);
      continue;
    }
    const rawTime = conversation.updatedAt || conversation.startedAt;
    const parsed = new Date(rawTime);
    const ts = Number.isNaN(parsed.getTime()) ? todayStart : parsed.getTime();
    if (ts >= todayStart) {
      buckets.today.push(conversation);
    } else if (ts >= last7Start) {
      buckets.last7Days.push(conversation);
    } else if (ts >= last30Start) {
      buckets.last30Days.push(conversation);
    } else {
      buckets.older.push(conversation);
    }
  }

  const order: ConversationTimeBucketKey[] = [
    "pinned",
    "today",
    "last7Days",
    "last30Days",
    "older",
  ];
  return order
    .filter((key) => buckets[key].length > 0)
    .map((key) => ({ key, items: buckets[key] }));
}
