import type { ConversationSummary } from "../../conversations/conversations.ts";

export type ConversationTimeBucketKey = "today" | "last7Days" | "last30Days" | "older";

export interface ConversationTimeGroup {
  key: ConversationTimeBucketKey;
  items: ConversationSummary[];
}

function localDayStartMs(date: Date): number {
  return new Date(date.getFullYear(), date.getMonth(), date.getDate()).getTime();
}

/**
 * 将对话按 DeepSeek 风格的本地时间区间分组：
 * 今天 / 7 天内 / 30 天内 / 更早。
 * 正在进行的活跃会话优先排在「今天」最前面；空分组不输出。
 */
export function groupConversationsByTime(
  conversations: ConversationSummary[],
  activeId?: string,
  now: Date = new Date(),
): ConversationTimeGroup[] {
  const todayStart = localDayStartMs(now);
  const msPerDay = 24 * 60 * 60 * 1000;
  const last7Start = todayStart - 6 * msPerDay;
  const last30Start = todayStart - 29 * msPerDay;

  const buckets: Record<ConversationTimeBucketKey, ConversationSummary[]> = {
    today: [],
    last7Days: [],
    last30Days: [],
    older: [],
  };

  for (const conversation of conversations) {
    if (conversation.id === activeId || conversation.active) {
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

  const order: ConversationTimeBucketKey[] = ["today", "last7Days", "last30Days", "older"];
  return order
    .filter((key) => buckets[key].length > 0)
    .map((key) => ({ key, items: buckets[key] }));
}
