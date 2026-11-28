import { memo, useEffect, useRef, useState } from "react";
import { Check, ChevronDown, Download, LoaderCircle, Plus, Sparkles, UserCheck } from "lucide-react";
import { useTranslation } from "react-i18next";

import { timestamp } from "../../app/app-utils";
import type { LookupOrigin } from "../../app/app-types";
import {
  interfaceLayoutPixels,
  readAppliedInterfaceScaleFactor,
} from "../../app/interface-scale";
import { contentLanguageTag } from "../../app/ui-language";
import { useTranslationPartials } from "../../core-client/realtime-state";
import { localEngineApi } from "../../settings/local-engine-api";
import { speakersApi, type SceneMember, type SpeakerProfileSummary } from "../../speakers/api";
import {
  subtitleCopyText,
  subtitleSelectionCopyText,
  type SubtitleAnalysisOutcome,
  type SubtitleCopyMode,
} from "../subtitle-actions";
import type { Subtitle } from "../types";
import { publishSpeakerIdentity, useSpeakerIdentity } from "../speaker-state";
import { isAudioTrack, isOtherPlayerSource } from "../player-history";
import { formatReadableSentences } from "../sentence-format";
import { SubtitleAnalysisPopover } from "./SubtitleAnalysisPopover";
import { SubtitleContextMenu } from "./SubtitleContextMenu";
import { MessageSourceIcon } from "./MessageSourceIcon";

type SubtitleSource = NonNullable<Subtitle["source"]>;

export const SubtitleBubble = memo(function SubtitleBubble({
  subtitle,
  playerName,
  focused,
  selected,
  selection,
  onClearSelection,
  onSelect,
  onTranslate,
  onAddLearning,
  onOpenLearning,
  onAnalyzeSentence,
  onAddLearningSelection,
  onOpenLearningSelection,
  onAnalyzeSelection,
  onOpenLearningItem,
  onCopyFeedback,
  translating = false,
  learningBusy = false,
  learningCaptured = false,
  selectionLearningBusy = false,
  selectionLearningCaptured = false,
}: {
  subtitle: Subtitle;
  playerName?: string;
  focused: boolean;
  selected: boolean;
  selectionActive?: boolean;
  selection: Subtitle[] | null;
  onClearSelection: () => void;
  onSelect: (context: string, origin?: LookupOrigin) => Promise<void>;
  onTranslate?: (subtitleId: number) => void;
  onAddLearning?: (subtitle: Subtitle) => Promise<unknown>;
  onOpenLearning?: (subtitle: Subtitle) => Promise<unknown>;
  onAnalyzeSentence?: (subtitle: Subtitle) => Promise<SubtitleAnalysisOutcome | null>;
  onAddLearningSelection?: (subtitles: Subtitle[]) => Promise<unknown>;
  onOpenLearningSelection?: (subtitles: Subtitle[]) => Promise<unknown>;
  onAnalyzeSelection?: (subtitles: Subtitle[]) => Promise<SubtitleAnalysisOutcome | null>;
  onOpenLearningItem?: (itemId: number) => void;
  onCopyFeedback: (tone: "success" | "error", text: string) => void;
  translating?: boolean;
  learningBusy?: boolean;
  learningCaptured?: boolean;
  selectionLearningBusy?: boolean;
  selectionLearningCaptured?: boolean;
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? "en-US";
  const source: SubtitleSource = subtitle.source ?? "speaker";
  const speaker = useSpeakerIdentity(subtitle.speaker);
  const mine = !isOtherPlayerSource(source);
  const translationPartials = useTranslationPartials(subtitle.id);
  const completedTranslations = subtitle.translations.filter(
    (translation) =>
      !translation.source_group || translation.source_group.subtitle_ids.at(-1) === subtitle.id,
  );
  const completedTranslation = completedTranslations[0];
  const fallbackPartial = subtitle.translation_partial
    ? [{ ...subtitle.translation_partial, preferred: true }]
    : [];
  const activePartials = translationPartials.length ? translationPartials : fallbackPartial;
  const partialLanguages = new Set(activePartials.map((partial) => partial.target_language));
  const visibleTranslations = [
    ...activePartials,
    ...completedTranslations.filter(
      (translation) => !partialLanguages.has(translation.target_language),
    ),
  ];
  const selectionMode = Boolean(selection?.length);
  const actionTranslation = selectionMode
    ? subtitleSelectionCopyText(selection!, "translation") || null
    : completedTranslation?.text ?? null;
  const actionLearningBusy = selectionMode ? selectionLearningBusy : learningBusy;
  const actionLearningCaptured = selectionMode ? selectionLearningCaptured : learningCaptured;
  const actionTargetKey = selectionMode
    ? `selection:${selection!.map((item) => item.id).join(",")}`
    : `subtitle:${subtitle.id ?? subtitle.created_at}`;
  const articleRef = useRef<HTMLElement>(null);
  const bubbleRef = useRef<HTMLDivElement>(null);
  const [menuPosition, setMenuPosition] = useState<ReturnType<typeof subtitleContextMenuPosition> | null>(null);
  const [selectedText, setSelectedText] = useState("");
  const [analysisState, setAnalysisState] = useState<"idle" | "analyzing" | "completed" | "error">("idle");
  const [analysisResult, setAnalysisResult] = useState<Extract<SubtitleAnalysisOutcome, { status: "completed" }> | null>(null);
  const [analysisPopoverOpen, setAnalysisPopoverOpen] = useState(false);
  const [speakerPickerOpen, setSpeakerPickerOpen] = useState(false);
  const [speakerPickerLoading, setSpeakerPickerLoading] = useState(false);
  const [roomMembers, setRoomMembers] = useState<SceneMember[]>([]);
  const [speakerProfiles, setSpeakerProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [speakerModelInstalled, setSpeakerModelInstalled] = useState(true);
  const [speakerModelId, setSpeakerModelId] = useState("speaker_campplus_zh_en");
  const [downloadingSpeakerModel, setDownloadingSpeakerModel] = useState(false);
  const [overrideSpeakerName, setOverrideSpeakerName] = useState<string | null>(null);
  const [overrideVrcUid, setOverrideVrcUid] = useState<string | null>(null);
  const [quickNewSpeakerName, setQuickNewSpeakerName] = useState("");
  const [quickVrcUserId, setQuickVrcUserId] = useState("");
  const [syncNoticeText, setSyncNoticeText] = useState<string | null>(null);
  const speakerPickerRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    setOverrideSpeakerName(null);
    setOverrideVrcUid(null);
    setSyncNoticeText(null);
  }, [subtitle.id, speaker?.display_name, speaker?.user_id]);

  useEffect(() => {
    if (!syncNoticeText) return;
    const timer = window.setTimeout(() => setSyncNoticeText(null), 4000);
    return () => window.clearTimeout(timer);
  }, [syncNoticeText]);

  useEffect(() => {
    if (!speakerPickerOpen) return;
    const onPointerDown = (event: PointerEvent) => {
      if (!speakerPickerRef.current?.contains(event.target as Node)) {
        setSpeakerPickerOpen(false);
      }
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [speakerPickerOpen]);

  const toggleSpeakerPicker = async () => {
    if (speakerPickerOpen) {
      setSpeakerPickerOpen(false);
      return;
    }
    setSpeakerPickerOpen(true);
    setSpeakerPickerLoading(true);
    setQuickNewSpeakerName(overrideSpeakerName ?? speaker?.display_name ?? "");
    setQuickVrcUserId(overrideVrcUid ?? speaker?.user_id ?? "");
    try {
      const resp = await speakersApi.list();
      setRoomMembers((resp.scene.members ?? []).filter((m) => !m.is_self && m.display_name.trim()));
      setSpeakerProfiles(resp.profiles ?? []);
      setSpeakerModelInstalled(resp.model_installed);
      if (resp.model_id) setSpeakerModelId(resp.model_id);
    } catch {
      setRoomMembers([]);
      setSpeakerProfiles([]);
    } finally {
      setSpeakerPickerLoading(false);
    }
  };

  const handleDownloadSpeakerModel = async () => {
    setDownloadingSpeakerModel(true);
    try {
      await localEngineApi.download(speakerModelId);
    } catch {
      setDownloadingSpeakerModel(false);
    }
  };

  const assignQuickSpeaker = async (
    target: {
      profile_id?: string | null;
      vrchat_user_id?: string;
      display_name?: string;
      sync_similar?: boolean;
    },
    label: string,
  ) => {
    if (subtitle.id === null) return;
    try {
      const res = await speakersApi.assignSubtitle(subtitle.id, {
        ...target,
        sync_similar: target.sync_similar ?? true,
      });
      if (res.speaker) {
        publishSpeakerIdentity(res.speaker);
      }
      setOverrideSpeakerName(res.speaker?.display_name || label);
      setOverrideVrcUid(res.vrchat_user_id ?? res.speaker?.user_id ?? target.vrchat_user_id ?? null);
      setQuickNewSpeakerName("");
      setQuickVrcUserId("");
      const updatedCount = res.updated_subtitle_ids?.length ?? 1;
      if (res.voiceprint_synced) {
        setSyncNoticeText(
          updatedCount > 1
            ? t("liveAudio.bubbleVpSyncedMany", { count: updatedCount })
            : t("liveAudio.bubbleVpSynced"),
        );
      } else {
        setSyncNoticeText(t("liveAudio.bubbleAssigned"));
      }
      setSpeakerPickerOpen(false);
    } catch {
      setSpeakerPickerOpen(false);
    }
  };

  const submitManualSpeakerSync = () => {
    const cleanName = quickNewSpeakerName.trim();
    const cleanUid = quickVrcUserId.trim();
    if (!cleanName && !cleanUid) return;
    const currentProfileId = speaker?.id?.startsWith("spk_") ? speaker.id : undefined;
    const updatingCurrentProfile = Boolean(
      currentProfileId
      && (cleanUid || (cleanName && cleanName === speaker?.display_name)),
    );
    void assignQuickSpeaker(
      {
        ...(updatingCurrentProfile ? { profile_id: currentProfileId } : {}),
        ...(cleanName ? { display_name: cleanName } : {}),
        ...(cleanUid ? { vrchat_user_id: cleanUid } : {}),
        sync_similar: true,
      },
      cleanName || cleanUid,
    );
  };
  const analysisAvailable = Boolean(selectionMode ? onAnalyzeSelection : onAnalyzeSentence);
  const analysisAvailableRef = useRef(analysisAvailable);
  analysisAvailableRef.current = analysisAvailable;
  const analysisTargetRef = useRef(actionTargetKey);
  analysisTargetRef.current = actionTargetKey;
  const origin: LookupOrigin = {
    id: subtitle.id,
    language: subtitle.language,
    source: subtitle.source ?? null,
    createdAt: subtitle.created_at,
    translation: completedTranslation?.source_group
      ? null
      : visibleTranslations[0]?.text ?? null,
  };

  useEffect(() => {
    setMenuPosition(null);
    setAnalysisState("idle");
    setAnalysisResult(null);
    setAnalysisPopoverOpen(false);
  }, [actionTargetKey, analysisAvailable]);

  const copyText = async (text: string) => {
    try {
      await navigator.clipboard.writeText(text);
      onCopyFeedback("success", t("live.contextMenu.copySuccess"));
    } catch {
      onCopyFeedback("error", t("live.contextMenu.copyFailed"));
    }
  };

  const copySubtitle = (mode: SubtitleCopyMode) => {
    const text = selectionMode
      ? subtitleSelectionCopyText(selection!, mode)
      : subtitleCopyText(
          mode === "bilingual"
            ? completedTranslation?.source_group?.text ?? subtitle.text
            : subtitle.text,
          completedTranslation?.text ?? null,
          mode,
        );
    void copyText(text);
  };

  const analyzeSentence = async () => {
    const analyze = selectionMode
      ? onAnalyzeSelection && (() => onAnalyzeSelection(selection!))
      : onAnalyzeSentence && (() => onAnalyzeSentence(subtitle));
    if (!analyze || analysisState === "analyzing") return;
    const targetKey = actionTargetKey;
    setAnalysisPopoverOpen(false);
    setAnalysisState("analyzing");
    try {
      const outcome = await analyze();
      if (!analysisAvailableRef.current || analysisTargetRef.current !== targetKey) return;
      if (!outcome) {
        setAnalysisState("error");
        return;
      }
      if (outcome.status === "completed") {
        setAnalysisResult(outcome);
        setAnalysisState("completed");
        setAnalysisPopoverOpen(true);
      } else {
        setAnalysisState("idle");
      }
    } catch {
      if (analysisAvailableRef.current && analysisTargetRef.current === targetKey) setAnalysisState("error");
    }
  };

  const openContextMenu = (clientX: number, clientY: number) => {
    if (!selected) onClearSelection();
    setAnalysisPopoverOpen(false);
    setSelectedText(selectedTextWithin(articleRef.current));
    setMenuPosition(subtitleContextMenuPosition(clientX, clientY));
  };

  return (
    <article
      ref={articleRef}
      data-subtitle-id={subtitle.id ?? undefined}
      className={`message-group source-${source} ${selected ? "subtitle-selected" : ""} ${focused ? "subtitle-search-focused" : ""}`}
      aria-selected={selected}
      aria-current={focused ? "true" : undefined}
      onContextMenu={(event) => {
        event.preventDefault();
        openContextMenu(event.clientX, event.clientY);
      }}
    >
      <div className="message-meta">
        {!mine && <MessageSourceIcon source={source} className="message-source-icon" chatboxLabel={t("chatbox.title")} />}
        {mine && <time>{timestamp(subtitle.created_at, locale)}</time>}
        {!mine && subtitle.id !== null ? (
          <div className="speaker-picker-wrap" ref={speakerPickerRef}>
            <button
              type="button"
              className="speaker-name speaker-name-picker"
              data-tooltip={t("gameOcr.quickSpeakerTooltip")}
              onClick={() => void toggleSpeakerPicker()}
            >
              <span>
                {overrideSpeakerName
                  ?? (source === "vrchat_chatbox"
                    ? speaker?.display_name || t("live.speakerNumber", { number: (speaker?.index ?? 0) + 1 })
                    : speaker?.display_name || t("live.speakerOther"))}
              </span>
              {(overrideVrcUid ?? speaker?.user_id) && (
                <span
                  className="speaker-meta-vrc-tag"
                  title={overrideVrcUid ?? speaker?.user_id ?? undefined}
                >
                  VRC
                </span>
              )}
              <ChevronDown size={11} aria-hidden="true" />
            </button>
            {syncNoticeText && (
              <span className="speaker-vp-synced-pill" role="status">
                <Check size={10} aria-hidden="true" />
                {syncNoticeText}
              </span>
            )}
            {speakerPickerOpen && (
              <div className="speaker-quick-popover" role="menu">
                {speakerPickerLoading ? (
                  <div className="speaker-quick-empty">
                    <LoaderCircle className="spinning" size={13} />
                  </div>
                ) : (
                  <>
                    {!speakerModelInstalled && (
                      <div className="speaker-quick-model-tip">
                        <span>{t("liveAudio.downloadModelInline")}</span>
                        <button
                          type="button"
                          className="speaker-quick-model-btn"
                          disabled={downloadingSpeakerModel}
                          onClick={() => void handleDownloadSpeakerModel()}
                        >
                          <Download size={11} aria-hidden="true" />
                          {downloadingSpeakerModel ? t("common.downloading") : t("liveAudio.downloadModelBtn")}
                        </button>
                      </div>
                    )}
                    {roomMembers.length > 0 && (
                      <div className="speaker-quick-group">
                        <div className="speaker-quick-heading">{t("gameOcr.quickSpeakerRoomMembers")}</div>
                        {roomMembers.map((member) => (
                          <button
                            key={member.user_id || member.display_name}
                            type="button"
                            className="speaker-quick-item"
                            title={member.user_id ?? undefined}
                            onClick={() => void assignQuickSpeaker(
                              {
                                vrchat_user_id: member.user_id ?? undefined,
                                display_name: member.display_name,
                              },
                              member.display_name,
                            )}
                          >
                            <UserCheck size={12} aria-hidden="true" />
                            <span className="speaker-quick-item-name">{member.display_name}</span>
                            {member.user_id && <span className="speaker-quick-vrc-tag">VRC</span>}
                          </button>
                        ))}
                      </div>
                    )}
                    {speakerProfiles.length > 0 && (
                      <div className="speaker-quick-group">
                        <div className="speaker-quick-heading">{t("gameOcr.quickSpeakerProfiles")}</div>
                        {speakerProfiles.slice(0, 14).map((profile) => (
                          <button
                            key={profile.id}
                            type="button"
                            className="speaker-quick-item"
                            title={profile.vrchat_user_id ?? undefined}
                            onClick={() => void assignQuickSpeaker(
                              { profile_id: profile.id },
                              profile.display_name,
                            )}
                          >
                            <span className="speaker-quick-dot" style={{ background: profile.color }} />
                            <span className="speaker-quick-item-name">{profile.display_name}</span>
                            {profile.vrchat_user_id && <span className="speaker-quick-vrc-tag">VRC</span>}
                            {profile.sample_count > 0 && (
                              <span className="speaker-quick-vp-count">{profile.sample_count}</span>
                            )}
                          </button>
                        ))}
                      </div>
                    )}
                    {roomMembers.length === 0 && speakerProfiles.length === 0 && (
                      <div className="speaker-quick-empty">{t("gameOcr.quickSpeakerEmpty")}</div>
                    )}
                    <div className="speaker-quick-create-fields">
                      <div className="speaker-quick-create">
                        <input
                          type="text"
                          value={quickNewSpeakerName}
                          placeholder={t("liveAudio.newSpeakerPlaceholder")}
                          onChange={(e) => setQuickNewSpeakerName(e.target.value)}
                          onKeyDown={(e) => {
                            if (e.key === "Enter") {
                              e.preventDefault();
                              submitManualSpeakerSync();
                            }
                          }}
                        />
                        <button
                          type="button"
                          className="speaker-quick-create-btn"
                          disabled={!quickNewSpeakerName.trim() && !quickVrcUserId.trim()}
                          aria-label={t("liveAudio.confirmSync")}
                          onClick={submitManualSpeakerSync}
                        >
                          <Plus size={12} />
                        </button>
                      </div>
                      <input
                        type="text"
                        className="speaker-quick-vrc-input"
                        value={quickVrcUserId}
                        placeholder={t("liveAudio.vrcUidPlaceholder")}
                        onChange={(e) => setQuickVrcUserId(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            e.preventDefault();
                            submitManualSpeakerSync();
                          }
                        }}
                      />
                    </div>
                  </>
                )}
              </div>
            )}
          </div>
        ) : (
          <span className="speaker-name">{source === "vrchat_chatbox" ? speaker?.display_name || t("live.speakerNumber", { number: (speaker?.index ?? 0) + 1 }) : source === "chatbox" ? playerName || t("chatbox.title") : mine ? playerName || t("live.microphoneMe") : speaker?.display_name || t("live.speakerOther")}</span>
        )}
        {source === "speaker" && !overrideSpeakerName && speaker && !speaker.display_name && <span>{t(isAudioTrack(speaker) ? "live.trackNumber" : "live.speakerNumber", { number: speaker.index + 1 })}</span>}
        {!mine && <time>{timestamp(subtitle.created_at, locale)}</time>}
        {source === "microphone" && <MessageSourceIcon source={source} className="message-source-icon" chatboxLabel={t("chatbox.title")} />}
        {source === "chatbox" && <MessageSourceIcon source={source} className="message-source-icon" chatboxLabel={t("chatbox.title")} />}
      </div>
      <div ref={bubbleRef} className="bubble">
        <p
          className="bubble-original"
          lang={contentLanguageTag(subtitle.language)}
          onMouseUp={(event) => {
            if (event.button === 0) {
              setAnalysisPopoverOpen(false);
              void onSelect(subtitle.text, origin);
            }
          }}
        >{formatReadableSentences(subtitle.text)}</p>
        {visibleTranslations.length > 0 && (
          <>
            <div className="bubble-translation-divider" aria-hidden="true" />
            {visibleTranslations.map((translation) => {
              const streaming = activePartials.some(
                (partial) => partial.target_language === translation.target_language,
              );
              const group = "source_group" in translation ? translation.source_group : undefined;
              return (
                <p
                  className={`bubble-translation ${streaming ? "streaming-translation" : ""}`}
                  lang={contentLanguageTag(translation.target_language)}
                  key={translation.target_language}
                >
                  {group && (
                    <small className="bubble-translation-group" data-tooltip={group.text}>
                      {t("live.sharedTranslation", { count: group.subtitle_ids.length })}
                    </small>
                  )}
                  {formatReadableSentences(translation.text)}
                  {streaming && <span className="streaming-ellipsis" aria-hidden="true">…</span>}
                </p>
              );
            })}
          </>
        )}
      </div>
      <div className="subtitle-actions">
        {analysisAvailable && analysisState === "analyzing" && (
          <span className="subtitle-analysis-feedback analyzing" role="status">
            <LoaderCircle className="spinning" size={13} />{t("live.contextMenu.analyzing")}
          </span>
        )}
        {analysisAvailable && analysisState === "completed" && analysisResult && (
          <button className="subtitle-analysis-feedback success" type="button" onClick={() => setAnalysisPopoverOpen(true)}>
            <Check size={13} />{t("live.contextMenu.analysisComplete")}
          </button>
        )}
        {analysisState === "error" && (selectionMode ? onAnalyzeSelection : onAnalyzeSentence) && (
          <button className="subtitle-analysis-feedback error" type="button" onClick={() => void analyzeSentence()}>
            <Sparkles size={13} />{t("live.contextMenu.analysisRetry")}
          </button>
        )}
      </div>
      {analysisAvailable && analysisPopoverOpen && analysisResult && (
        <SubtitleAnalysisPopover
          anchorRef={bubbleRef}
          analysis={analysisResult.analysis}
          onOpenLearning={onOpenLearningItem ? () => onOpenLearningItem(analysisResult.itemId) : undefined}
          onClose={() => setAnalysisPopoverOpen(false)}
        />
      )}
      {menuPosition && (
        <SubtitleContextMenu
          position={menuPosition}
          selectedText={selectedText}
          translation={actionTranslation}
          translating={selectionMode ? false : translating}
          learningBusy={actionLearningBusy}
          learningCaptured={actionLearningCaptured}
          analyzing={analysisState === "analyzing"}
          analysisComplete={analysisState === "completed"}
          onCopySelection={() => void copyText(selectedText)}
          onCopyOriginal={() => copySubtitle("original")}
          onCopyTranslation={() => copySubtitle("translation")}
          onCopyBilingual={() => copySubtitle("bilingual")}
          onTranslate={!selectionMode && onTranslate && subtitle.id !== null ? () => onTranslate(subtitle.id!) : undefined}
          onAnalyze={(selectionMode ? onAnalyzeSelection : onAnalyzeSentence) ? () => void analyzeSentence() : undefined}
          onLearning={selectionMode
            ? (onAddLearningSelection || onOpenLearningSelection)
              ? () => {
                  if (actionLearningCaptured && onOpenLearningSelection) void onOpenLearningSelection(selection!);
                  else if (onAddLearningSelection) void onAddLearningSelection(selection!);
                }
              : undefined
            : subtitle.id !== null && (onAddLearning || onOpenLearning)
              ? () => {
                  if (actionLearningCaptured && onOpenLearning) void onOpenLearning(subtitle);
                  else if (onAddLearning) void onAddLearning(subtitle);
                }
              : undefined}
          selectionCount={selectionMode ? selection!.length : undefined}
          onClearSelection={selectionMode ? onClearSelection : undefined}
          onClose={() => setMenuPosition(null)}
        />
      )}
    </article>
  );
});

function selectedTextWithin(root: HTMLElement | null): string {
  const selection = window.getSelection();
  if (!root || !selection?.anchorNode || !selection.focusNode) return "";
  if (!root.contains(selection.anchorNode) || !root.contains(selection.focusNode)) return "";
  return selection.toString().trim();
}

function subtitleContextMenuPosition(clientX: number, clientY: number) {
  const scale = readAppliedInterfaceScaleFactor();
  const x = interfaceLayoutPixels(clientX, scale);
  const y = interfaceLayoutPixels(clientY, scale);
  const viewportWidth = interfaceLayoutPixels(window.innerWidth, scale);
  const viewportHeight = interfaceLayoutPixels(window.innerHeight, scale);
  const width = 236;
  const expectedHeight = 330;
  const gap = 4;
  const side = viewportHeight - y >= expectedHeight ? "below" : "above";
  return {
    top: side === "below" ? y + gap : y - gap,
    left: Math.max(8, Math.min(x + gap, viewportWidth - width - 8)),
    side,
  } as const;
}
