import { useEffect, useState, type ReactNode } from "react";
import { ArrowDown, ArrowUp } from "lucide-react";
import { useTranslation } from "react-i18next";

import type { ApiProfileView } from "../../providers/types";
import { ModelBindingEditor } from "../../settings/api/ModelSelectionField";
import { PreferenceToggle } from "../../settings/SettingsControls";
import type { ConversationTitleSettings } from "../../settings/types";
import { speakersApi, type SpeakerSettings } from "../speakers/api";
import type {
  ModConversationSettings,
  TimelineMode,
  TitleDisplayMode,
  WorldTitlePartKey,
} from "./api";
import {
  DEFAULT_MOD_CONVERSATION_SETTINGS,
  DEFAULT_SPEAKER_SETTINGS,
  getCachedConversationSettings,
  getCachedModSettings,
  loadConversationSettings,
  loadModSettings,
  subscribeConversationSettings,
  subscribeModSettings,
  updateConversationSettings,
  updateModSettings,
} from "./mod-settings-store";

const ALL_WORLD_TITLE_PARTS: readonly WorldTitlePartKey[] = [
  "world",
  "room_type",
  "region",
  "room_number",
];

const WORLD_PREVIEW_SAMPLE: Record<WorldTitlePartKey, string> = {
  world: "Heart and Mind",
  room_type: "好友+",
  region: "JP",
  room_number: "#12345",
};

export function formatWorldPartsPreview(parts: readonly WorldTitlePartKey[]): string {
  const effective = parts.length ? parts : (["world", "room_type"] as const);
  return effective.map((part) => WORLD_PREVIEW_SAMPLE[part]).join(" - ");
}

export function ModConversationSettingsSlot({
  titleConfig,
  titleConfigured = false,
  profiles = [],
  onTitleConfigChange,
  languageSelect,
}: {
  titleConfig?: ConversationTitleSettings;
  titleConfigured?: boolean;
  profiles?: ApiProfileView[];
  onTitleConfigChange?: (patch: Partial<ConversationTitleSettings>) => void;
  languageSelect?: ReactNode;
}) {
  const { t } = useTranslation();
  const [speakerSettings, setSpeakerSettings] = useState<SpeakerSettings>(
    () => getCachedModSettings() ?? DEFAULT_SPEAKER_SETTINGS,
  );
  const [convSettings, setConvSettings] = useState<ModConversationSettings>(
    () => getCachedConversationSettings() ?? DEFAULT_MOD_CONVERSATION_SETTINGS,
  );
  const [savingSpeakerKey, setSavingSpeakerKey] = useState<keyof SpeakerSettings | null>(null);
  const [purgingAudio, setPurgingAudio] = useState(false);
  const [purgeNotice, setPurgeNotice] = useState<string | null>(null);
  const [savingConv, setSavingConv] = useState(false);

  const [summaryPromptDraft, setSummaryPromptDraft] = useState(convSettings.summary_prompt);
  const [summaryMaxCharsDraft, setSummaryMaxCharsDraft] = useState(String(convSettings.summary_max_chars));
  const [segmentsPromptDraft, setSegmentsPromptDraft] = useState(convSettings.segments_prompt);
  const [customSegmentsModel, setCustomSegmentsModel] = useState(
    Boolean(convSettings.segments_profile_id || convSettings.segments_model),
  );

  useEffect(() => {
    const unsubSpeaker = subscribeModSettings((next) => setSpeakerSettings(next));
    const unsubConv = subscribeConversationSettings((next) => {
      setConvSettings(next);
      setSummaryPromptDraft(next.summary_prompt);
      setSummaryMaxCharsDraft(String(next.summary_max_chars));
      setSegmentsPromptDraft(next.segments_prompt);
      setCustomSegmentsModel(Boolean(next.segments_profile_id || next.segments_model));
    });
    void loadModSettings()
      .then((loaded) => setSpeakerSettings(loaded))
      .catch(() => undefined);
    void loadConversationSettings()
      .then((loaded) => {
        setConvSettings(loaded);
        setSummaryPromptDraft(loaded.summary_prompt);
        setSummaryMaxCharsDraft(String(loaded.summary_max_chars));
        setSegmentsPromptDraft(loaded.segments_prompt);
        setCustomSegmentsModel(Boolean(loaded.segments_profile_id || loaded.segments_model));
      })
      .catch(() => undefined);
    return () => {
      unsubSpeaker();
      unsubConv();
    };
  }, []);

  const toggleSpeakerSetting = async (
    key: "auto_new_conversation" | "auto_generate_summary" | "save_audio_recordings",
    checked: boolean,
  ) => {
    if (savingSpeakerKey !== null) return;
    const previous = speakerSettings;
    setSpeakerSettings({ ...speakerSettings, [key]: checked });
    setSavingSpeakerKey(key);
    try {
      const saved = await updateModSettings({ [key]: checked });
      setSpeakerSettings(saved);
    } catch {
      setSpeakerSettings(previous);
    } finally {
      setSavingSpeakerKey(null);
    }
  };

  const updateAudioRetentionDays = async (days: number) => {
    if (savingSpeakerKey !== null) return;
    const previous = speakerSettings;
    setSpeakerSettings({
      ...speakerSettings,
      audio_retention_days: days,
      save_audio_recordings: days > 0,
    });
    setSavingSpeakerKey("audio_retention_days");
    try {
      const saved = await updateModSettings({
        audio_retention_days: days,
        save_audio_recordings: days > 0,
      });
      setSpeakerSettings(saved);
    } catch {
      setSpeakerSettings(previous);
    } finally {
      setSavingSpeakerKey(null);
    }
  };

  const handlePurgeCachedAudio = async () => {
    setPurgingAudio(true);
    setPurgeNotice(null);
    try {
      const res = await speakersApi.purgeCachedAudio();
      setPurgeNotice(t("speakers.purgeAudioDone", { count: res.deleted_files }));
      window.setTimeout(() => setPurgeNotice(null), 4000);
    } finally {
      setPurgingAudio(false);
    }
  };

  const patchConvSettings = async (patch: Partial<ModConversationSettings>) => {
    const previous = convSettings;
    setConvSettings({ ...convSettings, ...patch });
    setSavingConv(true);
    try {
      const saved = await updateConversationSettings(patch);
      setConvSettings(saved);
    } catch {
      setConvSettings(previous);
    } finally {
      setSavingConv(false);
    }
  };

  const handleTitleDisplayMode = (mode: TitleDisplayMode) => {
    void patchConvSettings({ title_display_mode: mode });
    if (onTitleConfigChange && titleConfig) {
      const wantAuto = mode === "ai";
      if (titleConfig.auto_generate !== wantAuto) {
        onTitleConfigChange({ auto_generate: wantAuto });
      }
    }
  };

  // Ordered parts list: enabled parts in their chosen order, followed by disabled parts in canonical order.
  const orderedParts: WorldTitlePartKey[] = [
    ...convSettings.world_title_parts,
    ...ALL_WORLD_TITLE_PARTS.filter((part) => !convSettings.world_title_parts.includes(part)),
  ];

  const toggleWorldPart = (part: WorldTitlePartKey) => {
    const enabled = convSettings.world_title_parts.includes(part);
    if (enabled) {
      if (convSettings.world_title_parts.length <= 1) return;
      void patchConvSettings({
        world_title_parts: convSettings.world_title_parts.filter((item) => item !== part),
      });
    } else {
      void patchConvSettings({
        world_title_parts: [...convSettings.world_title_parts, part],
      });
    }
  };

  const moveWorldPart = (part: WorldTitlePartKey, delta: -1 | 1) => {
    const index = convSettings.world_title_parts.indexOf(part);
    if (index < 0) return;
    const target = index + delta;
    if (target < 0 || target >= convSettings.world_title_parts.length) return;
    const next = [...convSettings.world_title_parts];
    const [moved] = next.splice(index, 1);
    next.splice(target, 0, moved);
    void patchConvSettings({ world_title_parts: next });
  };

  const commitSummaryMaxChars = () => {
    const parsed = Number.parseInt(summaryMaxCharsDraft, 10);
    const clamped = Number.isFinite(parsed)
      ? Math.max(120, Math.min(2000, parsed))
      : convSettings.summary_max_chars;
    setSummaryMaxCharsDraft(String(clamped));
    if (clamped !== convSettings.summary_max_chars) {
      void patchConvSettings({ summary_max_chars: clamped });
    }
  };

  const isWorldTitleMode = convSettings.title_display_mode === "world";
  const isAiTitleMode = convSettings.title_display_mode === "ai";

  return (
    <div className="mod-conversation-settings-slot">
      <div className="mod-conv-settings-block">
        <div className="mod-conv-settings-row">
          <div className="mod-conv-settings-copy">
            <strong>{t("modConversations.settings.titleDisplayModeTitle")}</strong>
            <small>{t("modConversations.settings.titleDisplayModeDesc")}</small>
          </div>
          <div
            className="theme-toggle-group"
            role="group"
            aria-label={t("modConversations.settings.titleDisplayModeTitle")}
          >
            {(["none", "world", "ai"] as const).map((mode) => (
              <button
                key={mode}
                type="button"
                aria-pressed={convSettings.title_display_mode === mode}
                className={convSettings.title_display_mode === mode ? "active" : ""}
                disabled={savingConv}
                onClick={() => handleTitleDisplayMode(mode)}
              >
                {t(`modConversations.settings.titleDisplayModes.${mode}`)}
              </button>
            ))}
          </div>
        </div>

        {isAiTitleMode && !titleConfigured && (
          <p className="settings-field-note">{t("settings.conversationTitles.configureFirst")}</p>
        )}

        {languageSelect}

        {isWorldTitleMode && (
          <div className="mod-world-format-box">
            <div className="mod-world-format-head">
              <strong>{t("modConversations.settings.worldTitleFormatTitle")}</strong>
              <span className="mod-world-format-preview" aria-live="polite">
                {formatWorldPartsPreview(convSettings.world_title_parts)}
              </span>
            </div>
            <ul className="mod-world-format-list">
              {orderedParts.map((part) => {
                const enabledIndex = convSettings.world_title_parts.indexOf(part);
                const enabled = enabledIndex >= 0;
                const isOnlyEnabled = enabled && convSettings.world_title_parts.length <= 1;
                return (
                  <li key={part} className={`mod-world-format-item${enabled ? " enabled" : ""}`}>
                    <label className="mod-world-format-check">
                      <input
                        type="checkbox"
                        checked={enabled}
                        disabled={savingConv || isOnlyEnabled}
                        onChange={() => toggleWorldPart(part)}
                      />
                      <span>{t(`modConversations.settings.worldTitleParts.${part}`)}</span>
                    </label>
                    {enabled && (
                      <div className="mod-world-format-order-btns">
                        <button
                          type="button"
                          className="secondary-button mod-world-order-btn"
                          aria-label={t("modConversations.settings.moveUp")}
                          disabled={savingConv || enabledIndex === 0}
                          onClick={() => moveWorldPart(part, -1)}
                        >
                          <ArrowUp size={12} />
                        </button>
                        <button
                          type="button"
                          className="secondary-button mod-world-order-btn"
                          aria-label={t("modConversations.settings.moveDown")}
                          disabled={savingConv || enabledIndex === convSettings.world_title_parts.length - 1}
                          onClick={() => moveWorldPart(part, 1)}
                        >
                          <ArrowDown size={12} />
                        </button>
                      </div>
                    )}
                  </li>
                );
              })}
            </ul>
          </div>
        )}

        <PreferenceToggle
          title={t("modConversations.settings.autoNewConversationTitle")}
          description={
            isWorldTitleMode
              ? t("modConversations.settings.autoNewConversationDesc")
              : t("modConversations.settings.autoNewRequiresWorldMode")
          }
          checked={speakerSettings.auto_new_conversation}
          disabled={savingSpeakerKey !== null || !isWorldTitleMode}
          onChange={(checked) => void toggleSpeakerSetting("auto_new_conversation", checked)}
        />
      </div>

      <div className="mod-conv-settings-block">
        <PreferenceToggle
          title={t("modConversations.settings.autoSummaryTitle")}
          description={t("modConversations.settings.autoSummaryDesc")}
          checked={speakerSettings.auto_generate_summary}
          disabled={savingSpeakerKey !== null}
          onChange={(checked) => void toggleSpeakerSetting("auto_generate_summary", checked)}
        />
        <div className="mod-conv-subfields">
          <label className="field">
            <span>{t("modConversations.settings.summaryMaxCharsTitle")}</span>
            <input
              type="number"
              min={120}
              max={2000}
              step={20}
              value={summaryMaxCharsDraft}
              disabled={savingConv}
              onChange={(event) => setSummaryMaxCharsDraft(event.target.value)}
              onBlur={commitSummaryMaxChars}
            />
          </label>
          <label className="field">
            <span>{t("modConversations.settings.summaryPromptTitle")}</span>
            <textarea
              rows={2}
              value={summaryPromptDraft}
              disabled={savingConv}
              placeholder={t("modConversations.settings.summaryPromptPlaceholder")}
              onChange={(event) => setSummaryPromptDraft(event.target.value)}
              onBlur={() => {
                if (summaryPromptDraft.trim() !== convSettings.summary_prompt) {
                  void patchConvSettings({ summary_prompt: summaryPromptDraft.trim() });
                }
              }}
            />
          </label>
        </div>
      </div>

      <div className="mod-conv-settings-block">
        <div className="mod-conv-settings-row">
          <div className="mod-conv-settings-copy">
            <strong>{t("modConversations.settings.saveAudioTitle")}</strong>
            <small>{t("modConversations.settings.saveAudioDesc")}</small>
          </div>
          <div className="mod-conv-audio-retention-controls">
            <select
              aria-label={t("modConversations.settings.saveAudioTitle")}
              value={speakerSettings.audio_retention_days ?? (speakerSettings.save_audio_recordings ? 3 : 0)}
              disabled={savingSpeakerKey !== null}
              onChange={(event) => void updateAudioRetentionDays(Number(event.target.value))}
            >
              <option value={0}>{t("speakers.retentionOff")}</option>
              <option value={1}>{t("speakers.retention1d")}</option>
              <option value={3}>{t("speakers.retention3d")}</option>
              <option value={7}>{t("speakers.retention7d")}</option>
            </select>
            <button
              type="button"
              className="secondary-button"
              disabled={purgingAudio}
              onClick={() => void handlePurgeCachedAudio()}
            >
              {purgingAudio ? t("common.loading") : t("speakers.purgeAudioBtn")}
            </button>
          </div>
        </div>
        {purgeNotice && <p className="settings-field-note">{purgeNotice}</p>}
      </div>

      <div className="mod-conv-settings-block">
        <div className="mod-conv-settings-row">
          <div className="mod-conv-settings-copy">
            <strong>{t("modConversations.settings.timelineModeTitle")}</strong>
            <small>{t("modConversations.settings.timelineModeDesc")}</small>
          </div>
          <div
            className="theme-toggle-group"
            role="group"
            aria-label={t("modConversations.settings.timelineModeTitle")}
          >
            {(["world", "ai"] as const).map((mode: TimelineMode) => (
              <button
                key={mode}
                type="button"
                aria-pressed={convSettings.timeline_mode === mode}
                className={convSettings.timeline_mode === mode ? "active" : ""}
                disabled={savingConv}
                onClick={() => void patchConvSettings({ timeline_mode: mode })}
              >
                {t(`modConversations.settings.timelineModes.${mode}`)}
              </button>
            ))}
          </div>
        </div>

        {convSettings.timeline_mode === "world" && (
          <PreferenceToggle
            title={t("modConversations.settings.timelineFallbackAiTitle")}
            description={t("modConversations.settings.timelineFallbackAiDesc")}
            checked={convSettings.timeline_fallback_ai}
            disabled={savingConv}
            onChange={(checked) => void patchConvSettings({ timeline_fallback_ai: checked })}
          />
        )}

        <PreferenceToggle
          title={t("modConversations.settings.autoSegmentsTitle")}
          description={t("modConversations.settings.autoSegmentsDesc")}
          checked={convSettings.auto_generate_segments}
          disabled={savingConv}
          onChange={(checked) => void patchConvSettings({ auto_generate_segments: checked })}
        />

        <div className="mod-conv-subfields">
          <label className="field">
            <span>{t("modConversations.settings.segmentsPromptTitle")}</span>
            <textarea
              rows={2}
              value={segmentsPromptDraft}
              disabled={savingConv}
              placeholder={t("modConversations.settings.segmentsPromptPlaceholder")}
              onChange={(event) => setSegmentsPromptDraft(event.target.value)}
              onBlur={() => {
                if (segmentsPromptDraft.trim() !== convSettings.segments_prompt) {
                  void patchConvSettings({ segments_prompt: segmentsPromptDraft.trim() });
                }
              }}
            />
          </label>

          <div className="mod-segments-model-box">
            <div className="mod-conv-settings-row">
              <div className="mod-conv-settings-copy">
                <strong>{t("modConversations.settings.segmentsModelTitle")}</strong>
                <small>{t("modConversations.settings.segmentsModelDesc")}</small>
              </div>
              <div className="theme-toggle-group" role="group" aria-label={t("modConversations.settings.segmentsModelTitle")}>
                <button
                  type="button"
                  aria-pressed={!customSegmentsModel}
                  className={!customSegmentsModel ? "active" : ""}
                  disabled={savingConv}
                  onClick={() => {
                    setCustomSegmentsModel(false);
                    if (convSettings.segments_profile_id || convSettings.segments_model) {
                      void patchConvSettings({ segments_profile_id: null, segments_model: "" });
                    }
                  }}
                >
                  {t("settings.modelAssignments.followingDefault")}
                </button>
                <button
                  type="button"
                  aria-pressed={customSegmentsModel}
                  className={customSegmentsModel ? "active" : ""}
                  disabled={savingConv}
                  onClick={() => setCustomSegmentsModel(true)}
                >
                  {t("settings.modelAssignments.independent")}
                </button>
              </div>
            </div>
            {customSegmentsModel && (
              <ModelBindingEditor
                value={{
                  backend: "api",
                  profile_id: convSettings.segments_profile_id,
                  model: convSettings.segments_model,
                }}
                profiles={profiles}
                capability="text_generation"
                disabled={savingConv}
                hideBackend
                onChange={(next) => {
                  void patchConvSettings({
                    segments_profile_id: next.profile_id,
                    segments_model: next.model,
                  });
                }}
              />
            )}
          </div>
        </div>
      </div>
    </div>
  );
}
