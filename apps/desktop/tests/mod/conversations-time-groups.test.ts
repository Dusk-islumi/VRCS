import assert from "node:assert/strict";
import test from "node:test";

import { conversationsFromCatalog } from "../../src/conversations/conversations.ts";
import { groupConversationsByTime } from "../../src/mod/conversations/time-groups.ts";

test("groupConversationsByTime splits conversations into today, 7 days, 30 days, and older", () => {
  const now = new Date(2026, 10, 29, 18, 0, 0); // 2026-11-29 18:00 local
  const mk = (id: string, date: Date, active = false) => ({
    id,
    started_at: date.toISOString(),
    ended_at: active ? null : date.toISOString(),
    automatic_title: id,
    custom_title: null,
    icon: null,
    subtitle_count: 3,
    updated_at: date.toISOString(),
    active,
  });
  const summaries = conversationsFromCatalog({
    conversations: [
      mk("older", new Date(2026, 9, 15, 10, 0, 0)),
      mk("within30", new Date(2026, 10, 10, 10, 0, 0)),
      mk("within7", new Date(2026, 10, 25, 10, 0, 0)),
      mk("today-past", new Date(2026, 10, 29, 9, 0, 0)),
      mk("active-now", new Date(2026, 10, 28, 22, 0, 0), true),
    ],
  });

  const groups = groupConversationsByTime(summaries, "active-now", now);
  assert.deepEqual(
    groups.map((g) => ({ key: g.key, ids: g.items.map((i) => i.id) })),
    [
      { key: "today", ids: ["active-now", "today-past"] },
      { key: "last7Days", ids: ["within7"] },
      { key: "last30Days", ids: ["within30"] },
      { key: "older", ids: ["older"] },
    ],
  );

  const pinnedGroups = groupConversationsByTime(summaries, "active-now", now, new Set(["older", "today-past"]));
  assert.deepEqual(
    pinnedGroups.map((g) => ({ key: g.key, ids: g.items.map((i) => i.id) })),
    [
      { key: "pinned", ids: ["older", "today-past"] },
      { key: "today", ids: ["active-now"] },
      { key: "last7Days", ids: ["within7"] },
      { key: "last30Days", ids: ["within30"] },
    ],
  );
});
