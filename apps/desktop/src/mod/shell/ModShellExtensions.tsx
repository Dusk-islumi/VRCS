import { lazy, Suspense, useEffect, useRef, type ReactNode } from "react";
import { Users } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { Page } from "../../app/app-types";
import type { ConversationSummary } from "../../conversations/conversations";
import type { SettingsSaveHandler } from "../../settings/hooks/useSettingsDraft";
import type { Settings } from "../../settings/types";
import { LiveModToolbarControls } from "../ocr/GameOcrRaceControl";
import { GlobalSearchModal } from "../search/GlobalSearchModal";
import { createGlobalSearchShortcutHandlers } from "./global-search-shortcut";

let speakersWorkspaceModule: Promise<typeof import("../speakers/SpeakersWorkspace")> | undefined;
let glossaryWorkspaceModule: Promise<typeof import("../glossary/GlossaryWorkspace")> | undefined;

function loadSpeakersWorkspace() {
  speakersWorkspaceModule ??= import("../speakers/SpeakersWorkspace").catch((error) => {
    speakersWorkspaceModule = undefined;
    throw error;
  });
  return speakersWorkspaceModule;
}

function loadGlossaryWorkspace() {
  glossaryWorkspaceModule ??= import("../glossary/GlossaryWorkspace").catch((error) => {
    glossaryWorkspaceModule = undefined;
    throw error;
  });
  return glossaryWorkspaceModule;
}

const SpeakersWorkspace = lazy(() => loadSpeakersWorkspace().then(
  ({ SpeakersWorkspace }) => ({ default: SpeakersWorkspace }),
));
const GlossaryWorkspace = lazy(() => loadGlossaryWorkspace().then(
  ({ GlossaryWorkspace }) => ({ default: GlossaryWorkspace }),
));

export function preloadModPage(page: Page) {
  if (page === "speakers") void loadSpeakersWorkspace().catch(() => undefined);
  if (page === "glossary") void loadGlossaryWorkspace().catch(() => undefined);
}

export function renderModPage({
  page,
  locale,
  initialSpeakerId,
  settings,
  onSave,
  onClearSettingsError,
  fallback,
}: {
  page: Page;
  locale: string;
  initialSpeakerId: string | null;
  settings?: Settings | null;
  onSave?: SettingsSaveHandler;
  onClearSettingsError?: () => void;
  fallback: ReactNode;
}): ReactNode {
  if (page === "speakers") {
    return (
      <Suspense fallback={fallback}>
        <SpeakersWorkspace locale={locale} initialSpeakerId={initialSpeakerId} />
      </Suspense>
    );
  }
  if (page === "glossary" && onSave && settings?.features.glossary !== false) {
    return (
      <Suspense fallback={fallback}>
        <GlossaryWorkspace
          settings={settings ?? null}
          onSave={onSave}
          onClearSettingsError={onClearSettingsError}
        />
      </Suspense>
    );
  }
  return null;
}

export function ModDockButtons({
  page,
  onPageChange,
  onPageIntent,
}: {
  page: Page;
  onPageChange: (page: Page) => void;
  onPageIntent?: (page: Page) => void;
}) {
  const { t } = useTranslation();
  const label = t("navigation.speakers");
  const active = page === "speakers";
  const intent = () => onPageIntent?.("speakers");
  return (
    <button
      type="button"
      className={`dock-button ${active ? "active" : ""}`}
      aria-label={label}
      aria-current={active ? "page" : undefined}
      data-tooltip={label}
      onFocus={intent}
      onPointerDown={intent}
      onPointerEnter={intent}
      onClick={() => onPageChange("speakers")}
    >
      <Users />
    </button>
  );
}

export function ModLiveToolbar({
  settings,
  onUpdateSettings,
  conversationId,
  onConversationSpeakersUpdated,
}: {
  settings: Settings | null;
  onUpdateSettings: (updater: (current: Settings) => Settings) => Promise<unknown>;
  conversationId: string | null;
  onConversationSpeakersUpdated: () => void;
}) {
  return (
    <LiveModToolbarControls
      translationMode={settings?.translation.mode}
      onToggleTranslation={settings ? () => {
        void onUpdateSettings((current) => ({
          ...current,
          translation: {
            ...current.translation,
            mode: current.translation.mode === "automatic" ? "manual" : "automatic",
          },
        }));
      } : undefined}
      conversationId={conversationId}
      onConversationSpeakersUpdated={onConversationSpeakersUpdated}
    />
  );
}

export function ModGlobalOverlays({
  page,
  coreReady,
  conversations,
  globalSearchOpen,
  setGlobalSearchOpen,
  onSelectConversation,
  onSelectSubtitle,
  onOpenSpeakerProfile,
}: {
  page: Page;
  coreReady: boolean;
  conversations: ConversationSummary[];
  globalSearchOpen: boolean;
  setGlobalSearchOpen: (next: boolean | ((current: boolean) => boolean)) => void;
  onSelectConversation: (conversationId: string) => void;
  onSelectSubtitle: (conversationId: string, subtitleId: number) => void;
  onOpenSpeakerProfile: (profileId: string) => void;
}) {
  const pageRef = useRef(page);
  pageRef.current = page;

  useEffect(() => {
    const { onCaptureKeyDown, onBubbleKeyDown } = createGlobalSearchShortcutHandlers({
      getPage: () => pageRef.current,
      onOpen: () => setGlobalSearchOpen(true),
      onToggle: () => setGlobalSearchOpen((current) => !current),
    });
    window.addEventListener("keydown", onCaptureKeyDown, { capture: true });
    window.addEventListener("keydown", onBubbleKeyDown);
    return () => {
      window.removeEventListener("keydown", onCaptureKeyDown, { capture: true });
      window.removeEventListener("keydown", onBubbleKeyDown);
    };
  }, [setGlobalSearchOpen]);

  return (
    <GlobalSearchModal
      open={globalSearchOpen}
      coreReady={coreReady}
      conversations={conversations}
      onClose={() => setGlobalSearchOpen(false)}
      onSelectConversation={onSelectConversation}
      onSelectSubtitle={onSelectSubtitle}
      onOpenSpeakerProfile={onOpenSpeakerProfile}
    />
  );
}
