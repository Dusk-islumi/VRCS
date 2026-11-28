import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import {
  Check,
  Layers,
  Radio,
  ScanText,
  ShieldCheck,
  Sparkles,
  Users,
  Volume2,
  X,
} from "lucide-react";

import { speakersApi, type SpeakerProfileSummary } from "../speakers/api";
import {
  oscRelayApi,
  type OscRelaySettings,
  type OscRelayStatus,
} from "./osc-relay-api";

export function LiveOscRelayControl() {
  const { t } = useTranslation();
  const [open, setOpen] = useState(false);
  const [status, setStatus] = useState<OscRelayStatus | null>(null);
  const [profiles, setProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [prefixDraft, setPrefixDraft] = useState("[世界]");
  const [busy, setBusy] = useState(false);
  const [feedback, setFeedback] = useState<string | null>(null);
  const wrapRef = useRef<HTMLDivElement>(null);

  const loadStatus = useCallback(async () => {
    try {
      const next = await oscRelayApi.get();
      setStatus(next);
      setPrefixDraft(next.settings.world_prefix);
    } catch {
      // Ignore transient startup polling errors
    }
  }, []);

  const loadProfiles = useCallback(async () => {
    try {
      const list = await speakersApi.list();
      setProfiles(list.profiles ?? []);
    } catch {
      // Optional voiceprint list
    }
  }, []);

  useEffect(() => {
    void loadStatus();
  }, [loadStatus]);

  useEffect(() => {
    if (!open) return;
    void loadStatus();
    void loadProfiles();
    const timer = window.setInterval(() => {
      void loadStatus();
    }, 3500);
    return () => window.clearInterval(timer);
  }, [open, loadStatus, loadProfiles]);

  useEffect(() => {
    if (!open) return;
    const onPointerDown = (e: PointerEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open]);

  const saveSettings = async (patch: Partial<OscRelaySettings>) => {
    if (!status) return;
    setBusy(true);
    setFeedback(null);
    try {
      const merged: OscRelaySettings = { ...status.settings, ...patch };
      const updated = await oscRelayApi.update(merged);
      setStatus(updated);
      setPrefixDraft(updated.settings.world_prefix);
    } catch (reason) {
      setFeedback(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  const toggleAllowedProfile = (profileId: string) => {
    if (!status) return;
    const current = new Set(status.settings.allowed_profile_ids);
    if (current.has(profileId)) current.delete(profileId);
    else current.add(profileId);
    void saveSettings({ allowed_profile_ids: Array.from(current) });
  };

  const settings = status?.settings;
  const active = Boolean(status?.osc_enabled && settings?.enabled);
  const isNetworkPlayersMode = status?.output_mode === "vrchat_players";
  const unitextActive = Boolean(
    status?.unitext_status.enabled && status?.unitext_status.active_tier,
  );

  return (
    <div className="game-ocr-popover-wrap" ref={wrapRef}>
      <button
        type="button"
        className={`live-mod-pill ${active ? "active" : ""}`}
        data-tooltip={t("oscRelay.tooltip")}
        onClick={() => {
          setOpen((v) => !v);
          void loadStatus();
        }}
      >
        {active ? <span className="pill-dot" aria-hidden="true" /> : <Radio size={13} />}
        <span>{t("oscRelay.pill")}</span>
      </button>

      {open && status && settings && (
        <div
          className="game-ocr-popover osc-relay-popover"
          role="dialog"
          aria-label={t("oscRelay.title")}
        >
          <div className="game-ocr-popover-head">
            <strong>
              <Radio size={15} /> {t("oscRelay.title")}
            </strong>
            <button
              type="button"
              className="secondary-button"
              onClick={() => setOpen(false)}
            >
              <X size={13} />
            </button>
          </div>
          <p className="game-ocr-popover-desc">{t("oscRelay.desc")}</p>

          {!status.osc_enabled && (
            <div className="osc-relay-warn">{t("oscRelay.oscDisabledHint")}</div>
          )}

          <label className="osc-relay-toggle-row osc-relay-master">
            <div>
              <strong>{t("oscRelay.enableRelay")}</strong>
              <span>{t("oscRelay.enableRelayHint")}</span>
            </div>
            <input
              type="checkbox"
              checked={settings.enabled}
              disabled={busy}
              onChange={(e) => void saveSettings({ enabled: e.target.checked })}
            />
          </label>

          <div className="osc-relay-section">
            <div className="osc-relay-section-title">{t("oscRelay.sourcesTitle")}</div>
            <div className="osc-relay-chip-grid">
              <button
                type="button"
                className={`speaker-chip ${settings.include_game_ocr ? "active" : ""}`}
                disabled={busy}
                onClick={() =>
                  void saveSettings({ include_game_ocr: !settings.include_game_ocr })
                }
              >
                <ScanText size={12} />
                {t("oscRelay.sourceGameOcr")}
              </button>
              <button
                type="button"
                className={`speaker-chip ${settings.include_world_audio ? "active" : ""}`}
                disabled={busy}
                onClick={() =>
                  void saveSettings({ include_world_audio: !settings.include_world_audio })
                }
              >
                <Volume2 size={12} />
                {t("oscRelay.sourceWorldAudio")}
              </button>
              <button
                type="button"
                className={`speaker-chip ${settings.include_player_voices ? "active" : ""}`}
                disabled={busy}
                onClick={() =>
                  void saveSettings({
                    include_player_voices: !settings.include_player_voices,
                  })
                }
              >
                <Users size={12} />
                {t("oscRelay.sourcePlayerVoices")}
              </button>
            </div>
          </div>

          <div className="osc-relay-card">
            <label className="osc-relay-toggle-row">
              <div>
                <strong>
                  <Layers size={13} /> {t("oscRelay.dualPathTitle")}
                </strong>
                <span>{t("oscRelay.dualPathHint")}</span>
              </div>
              <input
                type="checkbox"
                checked={settings.dual_world_audio_enabled}
                disabled={busy}
                onChange={(e) =>
                  void saveSettings({ dual_world_audio_enabled: e.target.checked })
                }
              />
            </label>
            <div className="osc-relay-badge-line">
              {status.world_audio_running ? (
                <span className="osc-relay-badge ok">{t("oscRelay.dualPathRunning")}</span>
              ) : isNetworkPlayersMode ? (
                <span className="osc-relay-badge">{t("oscRelay.dualPathReady")}</span>
              ) : (
                <span className="osc-relay-badge">{t("oscRelay.dualPathNeedsPlayersMode")}</span>
              )}
            </div>
          </div>

          <div className="osc-relay-card">
            <label className="osc-relay-toggle-row">
              <div>
                <strong>
                  <ShieldCheck size={13} /> {t("oscRelay.voiceprintFilterTitle")}
                </strong>
                <span>{t("oscRelay.voiceprintFilterHint")}</span>
              </div>
              <input
                type="checkbox"
                checked={settings.filter_vrc_players_by_voiceprint}
                disabled={busy}
                onChange={(e) =>
                  void saveSettings({
                    filter_vrc_players_by_voiceprint: e.target.checked,
                  })
                }
              />
            </label>
            {profiles.length > 0 && (
              <div className="osc-relay-whitelist">
                <div className="osc-relay-whitelist-head">
                  <span>{t("oscRelay.whitelistTitle")}</span>
                  {settings.allowed_profile_ids.length > 0 && (
                    <button
                      type="button"
                      className="live-audio-link-btn"
                      disabled={busy}
                      onClick={() => void saveSettings({ allowed_profile_ids: [] })}
                    >
                      {t("oscRelay.whitelistClear")}
                    </button>
                  )}
                </div>
                <div className="osc-relay-chip-grid">
                  {profiles.slice(0, 12).map((p) => {
                    const selected = settings.allowed_profile_ids.includes(p.id);
                    return (
                      <button
                        key={p.id}
                        type="button"
                        className={`speaker-chip ${selected ? "active" : ""}`}
                        disabled={busy}
                        onClick={() => toggleAllowedProfile(p.id)}
                      >
                        <span
                          className="speaker-dot-mini"
                          style={{ background: p.color }}
                          aria-hidden="true"
                        />
                        {p.display_name}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}
          </div>

          <div className="osc-relay-section">
            <label className="osc-relay-toggle-row compact">
              <span>{t("oscRelay.translationOnly")}</span>
              <input
                type="checkbox"
                checked={settings.translation_only}
                disabled={busy}
                onChange={(e) =>
                  void saveSettings({ translation_only: e.target.checked })
                }
              />
            </label>
            <label className="osc-relay-toggle-row compact">
              <span>{t("oscRelay.allowWhenMuted")}</span>
              <input
                type="checkbox"
                checked={settings.allow_when_muted}
                disabled={busy}
                onChange={(e) =>
                  void saveSettings({ allow_when_muted: e.target.checked })
                }
              />
            </label>
            <div className="osc-relay-prefix-row">
              <span>{t("oscRelay.prefixLabel")}</span>
              <input
                type="text"
                maxLength={20}
                value={prefixDraft}
                placeholder="[世界]"
                onChange={(e) => setPrefixDraft(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter") {
                    void saveSettings({ world_prefix: prefixDraft });
                  }
                }}
              />
              <button
                type="button"
                className="secondary-button"
                disabled={busy || prefixDraft === settings.world_prefix}
                onClick={() => void saveSettings({ world_prefix: prefixDraft })}
              >
                <Check size={12} />
              </button>
            </div>
          </div>

          <div className="osc-relay-unitext-note">
            <div className="osc-relay-unitext-head">
              <strong>
                <Sparkles size={13} /> {t("oscRelay.unitextTitle")}
              </strong>
              <span className={`osc-relay-badge ${unitextActive ? "ok" : ""}`}>
                {unitextActive
                  ? t("oscRelay.unitextActive", {
                      tier: status.unitext_status.active_tier ?? "",
                    })
                  : status.unitext_status.enabled
                    ? t("oscRelay.unitextDiscovering")
                    : t("oscRelay.unitextOff")}
              </span>
            </div>
            <p>{t("oscRelay.unitextDesc")}</p>
          </div>

          {feedback && <div className="game-ocr-last-line">{feedback}</div>}
        </div>
      )}
    </div>
  );
}
