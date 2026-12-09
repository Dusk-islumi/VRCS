import { useCallback, useEffect, useState } from "react";

import type { Page } from "../../app/app-types";
import type { AppWorkspace } from "../../app/useAppWorkspace";
import type { SettingsCategory } from "../../settings/settings-types";
import type { SpeakerProfileSummary } from "../speakers/api";

export interface ModShellStateParams {
  page: Page;
  setPage: (page: Page) => void;
  setSettingsInitialCategory: (category: SettingsCategory) => void;
  setSettingsNavigation: (next: null) => void;
  workspace: AppWorkspace;
}

/**
 * 把 Mod 版对 DesktopShell 的状态与回调集中在这里。
 *
 * 目的：`apps/desktop/src/app/DesktopShell.tsx` 是上游文件，每多一行 Mod 改动，
 * 同步上游时就多一处冲突。所以 Mod 自己用到的 useState / useCallback / useEffect
 * 全部收进这个 hook，外壳里只保留一行调用。
 */
export function useModShellState({
  page,
  setPage,
  setSettingsInitialCategory,
  setSettingsNavigation,
  workspace,
}: ModShellStateParams) {
  const { settings, selection, subtitles } = workspace;

  const [globalSearchOpen, setGlobalSearchOpen] = useState(false);
  const [globalSearchSpeaker, setGlobalSearchSpeaker] = useState<SpeakerProfileSummary | null>(null);
  const [initialSpeakerId, setInitialSpeakerId] = useState<string | null>(null);

  const openGlobalSearchForSpeaker = useCallback((speaker: SpeakerProfileSummary) => {
    setGlobalSearchSpeaker(speaker);
    setGlobalSearchOpen(true);
  }, []);

  const clearGlobalSearchSpeaker = useCallback(() => {
    setGlobalSearchSpeaker(null);
  }, []);
  const [learningSettingsPendingOpen, setLearningSettingsPendingOpen] = useState(false);

  const openGlossary = useCallback(() => {
    selection.clear();
    setPage("glossary");
  }, [selection.clear, setPage]);

  const openLearningSettings = useCallback(() => {
    selection.clear();
    setLearningSettingsPendingOpen(true);
    setPage("learning");
  }, [selection.clear, setPage]);

  const consumeLearningSettingsOpen = useCallback(() => {
    setLearningSettingsPendingOpen(false);
  }, []);

  useEffect(() => {
    if (settings.value && !settings.value.features?.glossary && page === "glossary") {
      setPage("live");
    }
  }, [page, setPage, settings.value]);

  useEffect(() => {
    if (page !== "learning") setLearningSettingsPendingOpen(false);
  }, [page]);

  const handlePageChange = useCallback((next: Page) => {
    selection.clear();
    if (next === "settings") {
      setSettingsNavigation(null);
      setSettingsInitialCategory("system");
    }
    setPage(next);
  }, [selection.clear, setPage, setSettingsInitialCategory, setSettingsNavigation]);

  const activeConversationId =
    workspace.conversations.selectedConversation?.id
    ?? workspace.conversations.activeConversation?.id
    ?? null;

  const handleConversationSpeakersUpdated = useCallback(() => {
    if (activeConversationId) void subtitles.openConversation(activeConversationId);
  }, [activeConversationId, subtitles.openConversation]);

  return {
    globalSearchOpen,
    setGlobalSearchOpen,
    globalSearchSpeaker,
    clearGlobalSearchSpeaker,
    openGlobalSearchForSpeaker,
    initialSpeakerId,
    setInitialSpeakerId,
    learningSettingsPendingOpen,
    consumeLearningSettingsOpen,
    openGlossary,
    openLearningSettings,
    handlePageChange,
    activeConversationId,
    handleConversationSpeakersUpdated,
  };
}
