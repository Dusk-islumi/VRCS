import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import {
  ArrowUpRight,
  Globe2,
  LoaderCircle,
  MessageSquare,
  Mic,
  ScanText,
  Search,
  SearchX,
  User,
  Users,
  Volume2,
  X,
} from "lucide-react";

import { conversationTime, timestamp } from "../../app/app-utils";
import { contentLanguageTag } from "../../app/ui-language";
import {
  matchingConversationTitles,
  type ConversationSummary,
} from "../../conversations/conversations";
import { ConversationIconView } from "../../conversations/ConversationSidebarItems";
import { speakersApi, type SpeakerProfileSummary } from "../speakers/api";
import {
  mergeModSubtitleSearchHits as mergeSubtitleSearchHits,
  modSearchApi,
  type ModSubtitleSearchHit as SubtitleSearchHit,
} from "./api";
import {
  isSubtitleSearchable,
  subtitleSearchMatchRange,
} from "../../subtitles/subtitle-search";

type SourceFilter = "all" | "speaker" | "microphone" | "game_ocr";

const SEARCH_DELAY_MS = 200;
const SEARCH_PAGE_SIZE = 40;

function HighlightedText({ text, query }: { text: string; query: string }) {
  const range = subtitleSearchMatchRange(text, query);
  if (!range) return text;
  return (
    <>
      {text.slice(0, range.start)}
      <mark>{text.slice(range.start, range.end)}</mark>
      {text.slice(range.end)}
    </>
  );
}

export function GlobalSearchModal({
  open,
  coreReady,
  conversations,
  initialSpeaker = null,
  onClearInitialSpeaker,
  onClose,
  onSelectConversation,
  onSelectSubtitle,
  onOpenSpeakerProfile,
}: {
  open: boolean;
  coreReady: boolean;
  conversations: ConversationSummary[];
  initialSpeaker?: SpeakerProfileSummary | null;
  onClearInitialSpeaker?: () => void;
  onClose: () => void;
  onSelectConversation: (conversationId: string) => void;
  onSelectSubtitle: (conversationId: string, subtitleId: number) => void;
  onOpenSpeakerProfile: (profileId: string) => void;
}) {
  const { t, i18n } = useTranslation();
  const locale = i18n.resolvedLanguage ?? "en-US";
  const [query, setQuery] = useState("");
  const [selectedSpeaker, setSelectedSpeaker] = useState<SpeakerProfileSummary | null>(null);
  const [sourceFilter, setSourceFilter] = useState<SourceFilter>("all");
  const [profiles, setProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [items, setItems] = useState<SubtitleSearchHit[]>([]);
  const [loading, setLoading] = useState(false);
  const [loadingMore, setLoadingMore] = useState(false);
  const [hasMore, setHasMore] = useState(false);
  const [failed, setFailed] = useState(false);
  const inputRef = useRef<HTMLInputElement>(null);
  const requestVersionRef = useRef(0);
  const controllerRef = useRef<AbortController | null>(null);

  const cancelRequest = useCallback(() => {
    controllerRef.current?.abort();
    controllerRef.current = null;
  }, []);

  useEffect(() => {
    if (!open || !initialSpeaker) return;
    setSelectedSpeaker(initialSpeaker);
    setQuery("");
    setSourceFilter("all");
    onClearInitialSpeaker?.();
  }, [initialSpeaker, onClearInitialSpeaker, open]);

  useEffect(() => {
    if (!open) return;
    window.requestAnimationFrame(() => inputRef.current?.focus());
    if (!coreReady) return;
    let cancelled = false;
    void speakersApi
      .list()
      .then((res) => {
        if (cancelled) return;
        const sorted = [...(res.profiles ?? [])].sort((a, b) => {
          if (b.utterance_count !== a.utterance_count) return b.utterance_count - a.utterance_count;
          return b.last_seen_at.localeCompare(a.last_seen_at);
        });
        setProfiles(sorted);
      })
      .catch(() => {
        // Optional speaker list
      });
    return () => {
      cancelled = true;
    };
  }, [coreReady, open]);

  useEffect(() => {
    if (!open) return;
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose, open]);

  const trimmedQuery = query.trim();
  const hasFilter = selectedSpeaker !== null || sourceFilter !== "all";
  const canSearchSubtitles = isSubtitleSearchable(trimmedQuery) || hasFilter;

  const matchingSpeakers = useMemo(() => {
    if (selectedSpeaker || !trimmedQuery) return [];
    const kw = trimmedQuery.toLocaleLowerCase();
    return profiles
      .filter((p) => {
        if (p.display_name.toLocaleLowerCase().includes(kw)) return true;
        if (p.vrchat_user_id?.toLocaleLowerCase().includes(kw)) return true;
        if (p.notes?.toLocaleLowerCase().includes(kw)) return true;
        return false;
      })
      .slice(0, 6);
  }, [profiles, selectedSpeaker, trimmedQuery]);

  const matchingConversations = useMemo(() => {
    if (hasFilter || !trimmedQuery) return [];
    return matchingConversationTitles(conversations, trimmedQuery).slice(0, 8);
  }, [conversations, hasFilter, trimmedQuery]);

  const profileById = useMemo(() => {
    const map = new Map<string, SpeakerProfileSummary>();
    for (const p of profiles) map.set(p.id, p);
    return map;
  }, [profiles]);

  const conversationById = useMemo(() => {
    const map = new Map<string, ConversationSummary>();
    for (const c of conversations) map.set(c.id, c);
    return map;
  }, [conversations]);

  useEffect(() => {
    if (!open) {
      cancelRequest();
      return;
    }
    cancelRequest();
    requestVersionRef.current += 1;
    const version = requestVersionRef.current;
    setItems([]);
    setHasMore(false);
    setFailed(false);
    setLoading(false);
    setLoadingMore(false);
    if (!coreReady || !canSearchSubtitles) return;

    const timer = window.setTimeout(async () => {
      const controller = new AbortController();
      controllerRef.current = controller;
      setLoading(true);
      try {
        const page = await modSearchApi.search(trimmedQuery, {
          limit: SEARCH_PAGE_SIZE,
          speakerProfileId: selectedSpeaker?.id ?? null,
          source: sourceFilter === "all" ? null : sourceFilter,
          signal: controller.signal,
        });
        if (version !== requestVersionRef.current) return;
        setItems(page.items);
        setHasMore(page.has_more);
      } catch {
        if (controller.signal.aborted || version !== requestVersionRef.current) return;
        setFailed(true);
      } finally {
        if (controllerRef.current === controller) controllerRef.current = null;
        if (version === requestVersionRef.current) setLoading(false);
      }
    }, SEARCH_DELAY_MS);
    return () => window.clearTimeout(timer);
  }, [
    canSearchSubtitles,
    cancelRequest,
    coreReady,
    open,
    selectedSpeaker?.id,
    sourceFilter,
    trimmedQuery,
  ]);

  useEffect(() => cancelRequest, [cancelRequest]);

  const loadMore = async () => {
    if (!coreReady || !canSearchSubtitles || loading || loadingMore || !hasMore) return;
    const version = requestVersionRef.current;
    const controller = new AbortController();
    controllerRef.current = controller;
    setLoadingMore(true);
    try {
      const page = await modSearchApi.search(trimmedQuery, {
        limit: SEARCH_PAGE_SIZE,
        offset: items.length,
        speakerProfileId: selectedSpeaker?.id ?? null,
        source: sourceFilter === "all" ? null : sourceFilter,
        signal: controller.signal,
      });
      if (version !== requestVersionRef.current) return;
      setItems((current) => mergeSubtitleSearchHits(current, page.items));
      setHasMore(page.has_more);
      setFailed(false);
    } catch {
      if (!controller.signal.aborted && version === requestVersionRef.current) {
        setFailed(true);
      }
    } finally {
      if (controllerRef.current === controller) controllerRef.current = null;
      if (version === requestVersionRef.current) setLoadingMore(false);
    }
  };

  if (!open) return null;

  const chooseSpeakerFilter = (profile: SpeakerProfileSummary, clearNameQuery = false) => {
    setSelectedSpeaker(profile);
    if (clearNameQuery) setQuery("");
    if (sourceFilter === "microphone" || sourceFilter === "game_ocr") {
      setSourceFilter("all");
    }
    window.requestAnimationFrame(() => inputRef.current?.focus());
  };

  const quickSpeakers = profiles.slice(0, 10);

  return createPortal(
    <div
      className="global-search-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label={t("globalSearch.title")}
      onPointerDown={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div className="global-search-modal">
        <div className="global-search-input-row">
          <Search size={18} className="global-search-leading-icon" aria-hidden="true" />
          {selectedSpeaker && (
            <span className="global-search-active-speaker">
              <span
                className="global-search-speaker-dot"
                style={{ background: selectedSpeaker.color }}
                aria-hidden="true"
              />
              <span>{selectedSpeaker.display_name}</span>
              <button
                type="button"
                aria-label={t("globalSearch.clearSpeaker")}
                onClick={() => {
                  setSelectedSpeaker(null);
                  window.requestAnimationFrame(() => inputRef.current?.focus());
                }}
              >
                <X size={12} />
              </button>
            </span>
          )}
          <input
            ref={inputRef}
            type="search"
            value={query}
            placeholder={
              selectedSpeaker
                ? t("globalSearch.placeholderWithSpeaker", { name: selectedSpeaker.display_name })
                : t("globalSearch.placeholder")
            }
            aria-label={t("globalSearch.title")}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Backspace" && !query && selectedSpeaker) {
                setSelectedSpeaker(null);
              }
            }}
          />
          {(query || selectedSpeaker || sourceFilter !== "all") && (
            <button
              type="button"
              className="global-search-clear-btn"
              aria-label={t("conversations.clearSearch")}
              onClick={() => {
                setQuery("");
                setSelectedSpeaker(null);
                setSourceFilter("all");
                inputRef.current?.focus();
              }}
            >
              <X size={15} />
            </button>
          )}
          <button
            type="button"
            className="global-search-esc-btn"
            onClick={onClose}
          >
            Esc
          </button>
        </div>

        <div className="global-search-filters">
          <div className="global-search-source-pills" role="group" aria-label={t("globalSearch.sourceFilterLabel")}>
            {(
              [
                { key: "all", label: t("globalSearch.sourceAll"), icon: Globe2 },
                { key: "speaker", label: t("globalSearch.sourceSpeaker"), icon: Volume2 },
                { key: "microphone", label: t("globalSearch.sourceSelf"), icon: Mic },
                { key: "game_ocr", label: t("globalSearch.sourceGameOcr"), icon: ScanText },
              ] as const
            ).map(({ key, label, icon: Icon }) => (
              <button
                key={key}
                type="button"
                className={`global-search-chip ${sourceFilter === key ? "active" : ""}`}
                onClick={() => {
                  setSourceFilter(key);
                  if (key === "microphone" || key === "game_ocr") {
                    setSelectedSpeaker(null);
                  }
                }}
              >
                <Icon size={12} />
                <span>{label}</span>
              </button>
            ))}
          </div>

          {quickSpeakers.length > 0 && (
            <div className="global-search-speaker-strip" aria-label={t("globalSearch.filterBySpeaker")}>
              <span className="global-search-strip-label">
                <Users size={12} />
                {t("globalSearch.bySpeaker")}
              </span>
              <div className="global-search-speaker-chips">
                {quickSpeakers.map((profile) => {
                  const active = selectedSpeaker?.id === profile.id;
                  return (
                    <button
                      key={profile.id}
                      type="button"
                      className={`global-search-chip ${active ? "active" : ""}`}
                      onClick={() => {
                        if (active) setSelectedSpeaker(null);
                        else chooseSpeakerFilter(profile, false);
                      }}
                    >
                      <span
                        className="global-search-speaker-dot"
                        style={{ background: profile.color }}
                        aria-hidden="true"
                      />
                      <span>{profile.display_name}</span>
                    </button>
                  );
                })}
              </div>
            </div>
          )}
        </div>

        <div className="global-search-body">
          {!canSearchSubtitles && !matchingSpeakers.length && !matchingConversations.length && (
            <div className="global-search-empty-guide">
              <Search size={24} aria-hidden="true" />
              <strong>{t("globalSearch.guideTitle")}</strong>
              <p>{t("globalSearch.guideDesc")}</p>
            </div>
          )}

          {matchingSpeakers.length > 0 && (
            <section className="global-search-section">
              <div className="global-search-section-head">
                <Users size={13} />
                <span>{t("globalSearch.sectionSpeakers", { count: matchingSpeakers.length })}</span>
              </div>
              <div className="global-search-speaker-list">
                {matchingSpeakers.map((profile) => (
                  <div key={profile.id} className="global-search-speaker-card">
                    <div className="global-search-speaker-card-info">
                      <span
                        className="global-search-speaker-dot large"
                        style={{ background: profile.color }}
                        aria-hidden="true"
                      />
                      <div className="global-search-speaker-card-text">
                        <strong>
                          <HighlightedText text={profile.display_name} query={trimmedQuery} />
                        </strong>
                        <span>
                          {t("globalSearch.speakerUtterances", { count: profile.utterance_count })}
                          {profile.vrchat_user_id ? ` · ${profile.vrchat_user_id}` : ""}
                        </span>
                      </div>
                    </div>
                    <div className="global-search-speaker-card-actions">
                      <button
                        type="button"
                        className="global-search-inline-btn primary"
                        onClick={() => chooseSpeakerFilter(profile, true)}
                      >
                        <User size={12} />
                        {t("globalSearch.filterOnlySpeaker")}
                      </button>
                      <button
                        type="button"
                        className="global-search-inline-btn"
                        onClick={() => {
                          onOpenSpeakerProfile(profile.id);
                          onClose();
                        }}
                      >
                        {t("globalSearch.openProfile")}
                        <ArrowUpRight size={12} />
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            </section>
          )}

          {matchingConversations.length > 0 && (
            <section className="global-search-section">
              <div className="global-search-section-head">
                <MessageSquare size={13} />
                <span>{t("globalSearch.sectionConversations", { count: matchingConversations.length })}</span>
              </div>
              <div className="global-search-hit-list">
                {matchingConversations.map((conversation) => (
                  <button
                    key={conversation.id}
                    type="button"
                    className="global-search-hit-card"
                    onClick={() => {
                      onSelectConversation(conversation.id);
                      onClose();
                    }}
                  >
                    <div className="global-search-hit-head">
                      <span className="global-search-hit-title">
                        <ConversationIconView icon={conversation.icon} size={14} />
                        <strong>
                          <HighlightedText text={conversation.title} query={trimmedQuery} />
                        </strong>
                      </span>
                      <time>
                        {conversationTime(conversation.startedAt, locale, t("date.today"), t("date.yesterday"))}
                      </time>
                    </div>
                  </button>
                ))}
              </div>
            </section>
          )}

          {canSearchSubtitles && (
            <section className="global-search-section">
              <div className="global-search-section-head">
                <Search size={13} />
                <span>
                  {selectedSpeaker
                    ? trimmedQuery
                      ? t("globalSearch.sectionSpeakerKeywordHits", {
                          name: selectedSpeaker.display_name,
                          count: items.length,
                        })
                      : t("globalSearch.sectionSpeakerRecent", {
                          name: selectedSpeaker.display_name,
                          count: items.length,
                        })
                    : t("globalSearch.sectionSubtitles", { count: items.length })}
                </span>
              </div>

              {loading && (
                <div className="global-search-status" role="status">
                  <LoaderCircle className="spinning" size={16} />
                  <span>{t("conversations.searching")}</span>
                </div>
              )}

              {!loading && failed && (
                <div className="global-search-status error" role="alert">
                  {t("conversations.searchFailed")}
                </div>
              )}

              {!loading && !failed && items.length === 0 && (
                <div className="global-search-status">
                  <SearchX size={18} />
                  <span>
                    {selectedSpeaker && trimmedQuery
                      ? t("globalSearch.speakerNoSay", {
                          name: selectedSpeaker.display_name,
                          query: trimmedQuery,
                        })
                      : selectedSpeaker
                        ? t("globalSearch.speakerNoRecords", { name: selectedSpeaker.display_name })
                        : t("conversations.searchEmpty")}
                  </span>
                </div>
              )}

              {!loading && items.length > 0 && (
                <div className="global-search-hit-list">
                  {items.map((hit) => {
                    const subtitleId = hit.subtitle.id;
                    const conversationId = hit.subtitle.conversation_id;
                    const conversation = conversationId ? conversationById.get(conversationId) : undefined;
                    const matchedProfile =
                      (hit.speaker_profile_id ? profileById.get(hit.speaker_profile_id) : undefined)
                      ?? (hit.subtitle.speaker?.id ? profileById.get(hit.subtitle.speaker.id) : undefined);
                    const speakerLabel =
                      hit.subtitle.source === "microphone"
                        ? t("globalSearch.sourceSelf")
                        : hit.subtitle.source === "game_ocr"
                          ? t("globalSearch.sourceGameOcr")
                          : matchedProfile?.display_name
                            ?? hit.subtitle.speaker?.display_name
                            ?? t("globalSearch.unknownSpeaker");
                    const speakerColor =
                      hit.subtitle.source === "microphone"
                        ? "var(--primary)"
                        : hit.subtitle.source === "game_ocr"
                          ? "#10b981"
                          : matchedProfile?.color ?? "var(--text-quiet)";
                    const matchedTranslation = hit.subtitle.translations.find(
                      (tr) => tr.text === hit.matched_text,
                    );
                    const secondaryLine =
                      hit.matched_field === "translation"
                        ? hit.subtitle.text
                        : hit.subtitle.translations[0]?.text ?? null;

                    return (
                      <button
                        key={`${conversationId ?? "x"}:${subtitleId ?? "y"}`}
                        type="button"
                        className="global-search-hit-card"
                        disabled={subtitleId === null || !conversationId}
                        onClick={() => {
                          if (subtitleId !== null && conversationId) {
                            onSelectSubtitle(conversationId, subtitleId);
                            onClose();
                          }
                        }}
                      >
                        <div className="global-search-hit-head">
                          <span className="global-search-hit-badges">
                            <span className="global-search-hit-speaker">
                              <span
                                className="global-search-speaker-dot"
                                style={{ background: speakerColor }}
                                aria-hidden="true"
                              />
                              <span>{speakerLabel}</span>
                            </span>
                            {conversation && (
                              <span className="global-search-hit-conv">{conversation.title}</span>
                            )}
                            {hit.world_name && (
                              <span className="global-search-hit-world">{hit.world_name}</span>
                            )}
                          </span>
                          <time>{timestamp(hit.subtitle.created_at, locale)}</time>
                        </div>

                        <div
                          className="global-search-hit-text"
                          lang={contentLanguageTag(
                            hit.matched_field === "original"
                              ? hit.subtitle.language
                              : matchedTranslation?.target_language,
                          )}
                        >
                          {trimmedQuery ? (
                            <HighlightedText text={hit.matched_text} query={trimmedQuery} />
                          ) : (
                            hit.matched_text
                          )}
                        </div>

                        {secondaryLine && secondaryLine !== hit.matched_text && (
                          <div
                            className="global-search-hit-subtext"
                            lang={contentLanguageTag(
                              hit.matched_field === "translation"
                                ? hit.subtitle.language
                                : hit.subtitle.translations[0]?.target_language,
                            )}
                          >
                            {secondaryLine}
                          </div>
                        )}
                      </button>
                    );
                  })}

                  {hasMore && (
                    <button
                      type="button"
                      className="conversation-search-load-more"
                      disabled={loadingMore}
                      onClick={() => void loadMore()}
                    >
                      {loadingMore && <LoaderCircle className="spinning" size={14} />}
                      {t(loadingMore ? "conversations.searching" : "conversations.searchMore")}
                    </button>
                  )}
                </div>
              )}
            </section>
          )}
        </div>
      </div>
    </div>,
    document.body,
  );
}
