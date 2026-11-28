import { useCallback, useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";
import {
  Camera,
  Check,
  Compass,
  Download,
  Eye,
  FlaskConical,
  Languages,
  Monitor,
  Play,
  RefreshCw,
  ScanText,
  Sparkles,
  Square,
  X,
} from "lucide-react";

import { useLiveDisplayMode, type LiveDisplayMode } from "../subtitles/live-display-mode";
import { LiveConversationAudioControl } from "../speakers/LiveConversationAudioControl";
import { LiveOscRelayControl } from "../osc/LiveOscRelayControl";
import {
  gameOcrApi,
  type GameOcrPreview,
  type GameOcrStatus,
  type OcrRegion,
} from "./game-ocr-api";

const REGION_PRESETS: Array<{ key: string; region: OcrRegion }> = [
  { key: "bottomStandard", region: { x: 0.12, y: 0.76, width: 0.76, height: 0.20 } },
  { key: "bottomWide", region: { x: 0.06, y: 0.72, width: 0.88, height: 0.24 } },
  { key: "topBand", region: { x: 0.12, y: 0.04, width: 0.76, height: 0.18 } },
];

const MODE_ORDER: LiveDisplayMode[] = ["smooth", "settled", "instant"];

function clampRegion(r: OcrRegion): OcrRegion {
  const x = Math.min(0.95, Math.max(0, r.x));
  const y = Math.min(0.95, Math.max(0, r.y));
  const width = Math.min(1 - x, Math.max(0.04, r.width));
  const height = Math.min(1 - y, Math.max(0.03, r.height));
  return { x, y, width, height };
}

/**
 * 将后端返回的 data:image/...;base64,... 转为 blob: 对象 URL。
 * Tauri CSP 的 img-src 仅允许 'self' 和 blob:，不放行 data: URL，必须走 blob: 才能正常渲染。
 */
function dataUrlToBlobUrl(dataUrl: string): string {
  const comma = dataUrl.indexOf(",");
  if (comma === -1) return dataUrl;
  const header = dataUrl.slice(0, comma);
  const mimeMatch = /^data:([^;]+);base64$/i.exec(header);
  if (!mimeMatch) return dataUrl;
  const binary = atob(dataUrl.slice(comma + 1));
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return URL.createObjectURL(new Blob([bytes], { type: mimeMatch[1] }));
}

export function LiveModToolbarControls({
  translationMode,
  onToggleTranslation,
  conversationId,
  onConversationSpeakersUpdated,
}: {
  translationMode?: "disabled" | "manual" | "automatic";
  onToggleTranslation?: () => void;
  conversationId?: string | null;
  onConversationSpeakersUpdated?: () => void;
} = {}) {
  const { t } = useTranslation();
  const [displayMode, setDisplayMode] = useLiveDisplayMode();
  const [open, setOpen] = useState(false);
  const [modalOpen, setModalOpen] = useState(false);
  const [status, setStatus] = useState<GameOcrStatus | null>(null);
  const [preview, setPreview] = useState<GameOcrPreview | null>(null);
  const [previewBlobUrl, setPreviewBlobUrl] = useState<string | null>(null);
  const [selectedMonitor, setSelectedMonitor] = useState<number | null>(null);
  const [draftRegion, setDraftRegion] = useState<OcrRegion>(REGION_PRESETS[0].region);
  const [busy, setBusy] = useState(false);
  const [capturing, setCapturing] = useState(false);
  const [testingBox, setTestingBox] = useState(false);
  const [modalTestResult, setModalTestResult] = useState<string | null>(null);
  const [feedback, setFeedback] = useState<string | null>(null);
  const [dragStart, setDragStart] = useState<{ x: number; y: number } | null>(null);
  const stageRef = useRef<HTMLDivElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!preview?.image_data_url) {
      setPreviewBlobUrl(null);
      return;
    }
    const url = dataUrlToBlobUrl(preview.image_data_url);
    setPreviewBlobUrl(url);
    return () => {
      if (url.startsWith("blob:")) URL.revokeObjectURL(url);
    };
  }, [preview?.image_data_url]);

  const refreshStatus = useCallback(async () => {
    try {
      const s = await gameOcrApi.status();
      setStatus(s);
    } catch {
      // ignore before core ready
    }
  }, []);

  useEffect(() => {
    void refreshStatus();
  }, [refreshStatus]);

  useEffect(() => {
    if (!open && !status?.running) return;
    const timer = window.setInterval(() => {
      void refreshStatus();
    }, open ? 1500 : 4000);
    return () => window.clearInterval(timer);
  }, [open, status?.running, refreshStatus]);

  useEffect(() => {
    if (!open || modalOpen) return;
    const onPointerDown = (e: PointerEvent) => {
      if (!wrapRef.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener("pointerdown", onPointerDown);
    return () => document.removeEventListener("pointerdown", onPointerDown);
  }, [open, modalOpen]);

  useEffect(() => {
    if (!modalOpen) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") setModalOpen(false);
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [modalOpen]);

  const cycleDisplayMode = () => {
    const idx = MODE_ORDER.indexOf(displayMode);
    const next = MODE_ORDER[(idx + 1) % MODE_ORDER.length];
    setDisplayMode(next);
  };

  const handleToggleOcr = async () => {
    setBusy(true);
    setFeedback(null);
    try {
      const next = status?.running ? await gameOcrApi.stop() : await gameOcrApi.start();
      setStatus(next);
    } catch (reason) {
      setFeedback(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  const captureMonitorPreview = async (monitorIdx?: number | null, preserveDraft = false) => {
    setCapturing(true);
    setModalTestResult(null);
    setFeedback(null);
    try {
      const shot = await gameOcrApi.previewCapture(monitorIdx);
      setPreview(shot);
      setSelectedMonitor(shot.selected_monitor_index);
      if (!preserveDraft) {
        setDraftRegion(shot.region);
      }
      setModalOpen(true);
    } catch (reason) {
      setFeedback(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setCapturing(false);
    }
  };

  const applyRegionConfig = async (region: OcrRegion, monitorIndex?: number | null) => {
    if (!status) return;
    const clean = clampRegion(region);
    try {
      const saved = await gameOcrApi.updateConfig({
        ...status.config,
        monitor_index: monitorIndex === undefined ? status.config.monitor_index : monitorIndex,
        region: clean,
      });
      setStatus((prev) => (prev ? { ...prev, config: saved } : prev));
      setDraftRegion(saved.region);
    } catch (reason) {
      setFeedback(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleSaveModalRegion = async () => {
    setBusy(true);
    try {
      await applyRegionConfig(draftRegion, selectedMonitor);
      setModalOpen(false);
    } finally {
      setBusy(false);
    }
  };

  const handleTestModalBox = async () => {
    setTestingBox(true);
    setModalTestResult(null);
    try {
      const outcome = await gameOcrApi.scanOnce({
        fullScreen: false,
        region: clampRegion(draftRegion),
        monitorIndex: selectedMonitor,
        dryRun: true,
      });
      setModalTestResult(
        outcome.text
          ? `${t("gameOcr.scanHit")} (${outcome.ocr_ms}ms): ${outcome.text}`
          : `${t("gameOcr.scanEmpty")} (${outcome.ocr_ms}ms)`,
      );
    } catch (reason) {
      setModalTestResult(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setTestingBox(false);
    }
  };

  const applyPollMs = async (poll_interval_ms: number) => {
    if (!status) return;
    try {
      const saved = await gameOcrApi.updateConfig({ ...status.config, poll_interval_ms });
      setStatus((prev) => (prev ? { ...prev, config: saved } : prev));
    } catch (reason) {
      setFeedback(reason instanceof Error ? reason.message : String(reason));
    }
  };

  const handleFullScreenFallback = async () => {
    setBusy(true);
    setFeedback(null);
    try {
      const outcome = await gameOcrApi.scanOnce({
        fullScreen: true,
        monitorIndex: status?.config.monitor_index ?? null,
      });
      setFeedback(outcome.text
        ? `${t("gameOcr.scanHit")} (${outcome.ocr_ms}ms): ${outcome.text.slice(0, 60)}`
        : t("gameOcr.scanEmpty"));
      await refreshStatus();
    } catch (reason) {
      setFeedback(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  const handleDownloadModel = async () => {
    setBusy(true);
    setFeedback(null);
    try {
      await gameOcrApi.downloadOcrModels();
      setFeedback(t("gameOcr.downloadingModel"));
    } catch (reason) {
      setFeedback(reason instanceof Error ? reason.message : String(reason));
    } finally {
      setBusy(false);
    }
  };

  const relPoint = (clientX: number, clientY: number) => {
    const rect = stageRef.current?.getBoundingClientRect();
    if (!rect || rect.width <= 0 || rect.height <= 0) return { x: 0, y: 0 };
    return {
      x: Math.min(1, Math.max(0, (clientX - rect.left) / rect.width)),
      y: Math.min(1, Math.max(0, (clientY - rect.top) / rect.height)),
    };
  };

  const activeRegion = status?.config.region ?? REGION_PRESETS[0].region;
  const trackingMode = status?.config.tracking_mode === "auto_track" ? "auto_track" : "fixed_hud";
  const handleTrackingMode = async (mode: "fixed_hud" | "auto_track") => {
    if (!status || status.config.tracking_mode === mode) return;
    setBusy(true);
    try {
      await gameOcrApi.updateConfig({ ...status.config, tracking_mode: mode });
      await refreshStatus();
    } finally {
      setBusy(false);
    }
  };
  const savedMonitorLabel = status?.config.monitor_index !== null && status?.config.monitor_index !== undefined
    ? `${t("gameOcr.monitorLabel", { index: status.config.monitor_index + 1 })}`
    : t("gameOcr.primaryAuto");
  const pxW = preview ? Math.round(draftRegion.width * preview.width) : 0;
  const pxH = preview ? Math.round(draftRegion.height * preview.height) : 0;
  const autoTranslateOn = translationMode === "automatic";

  return (
    <div className="live-mod-controls" ref={wrapRef}>
      {onToggleTranslation && (
        <button
          type="button"
          className={`live-mod-pill ${autoTranslateOn ? "active" : ""}`}
          data-tooltip={t(autoTranslateOn ? "gameOcr.quickTranslateOnTip" : "gameOcr.quickTranslateOffTip")}
          onClick={onToggleTranslation}
        >
          <Languages size={13} />
          <span>{t(autoTranslateOn ? "gameOcr.quickTranslateOn" : "gameOcr.quickTranslateOff")}</span>
        </button>
      )}
      <LiveConversationAudioControl
        conversationId={conversationId}
        onConversationUpdated={onConversationSpeakersUpdated}
      />
      <LiveOscRelayControl />
      <button
        type="button"
        className={`live-mod-pill ${displayMode !== "instant" ? "active" : ""}`}
        data-tooltip={t(`live.displayMode.${displayMode}Tip`)}
        onClick={cycleDisplayMode}
      >
        <Sparkles size={13} />
        <span>{t(`live.displayMode.${displayMode}`)}</span>
      </button>

      <div className="game-ocr-popover-wrap">
        <button
          type="button"
          className={`live-mod-pill ${status?.running ? "active" : ""}`}
          data-tooltip={t("gameOcr.tooltip")}
          onClick={() => {
            setOpen((v) => !v);
            void refreshStatus();
          }}
        >
          {status?.running ? <span className="pill-dot" aria-hidden="true" /> : <ScanText size={13} />}
          <span>
            {t("gameOcr.pill")}
            {status?.running && status.ocr_wins > 0 ? ` · ${status.ocr_wins}` : ""}
          </span>
        </button>

        {open && (
          <div className="game-ocr-popover" role="dialog" aria-label={t("gameOcr.title")}>
            <div className="game-ocr-popover-head">
              <strong><ScanText size={15} /> {t("gameOcr.title")}</strong>
              <button type="button" className="secondary-button" onClick={() => setOpen(false)}>
                <X size={13} />
              </button>
            </div>
            <p className="game-ocr-popover-desc">{t("gameOcr.desc")}</p>

            {status && !status.ocr_model_ready && (
              <div className="game-ocr-row">
                <button
                  type="button"
                  className="primary-button"
                  disabled={busy}
                  onClick={() => void handleDownloadModel()}
                >
                  <Download size={13} />
                  {t("gameOcr.downloadModel")}
                </button>
              </div>
            )}

            <div className="game-ocr-row">
              <button
                type="button"
                className={status?.running ? "secondary-button" : "primary-button"}
                disabled={busy || !status?.ocr_model_ready}
                onClick={() => void handleToggleOcr()}
              >
                {status?.running ? <Square size={13} /> : <Play size={13} />}
                {status?.running ? t("gameOcr.stop") : t("gameOcr.start")}
              </button>
              <button
                type="button"
                className="secondary-button"
                disabled={busy || capturing}
                onClick={() => void captureMonitorPreview(status?.config.monitor_index ?? null, false)}
              >
                <Camera size={13} />
                {capturing ? t("gameOcr.capturing") : t("gameOcr.pickRegion")}
              </button>
              <button
                type="button"
                className="secondary-button"
                disabled={busy || !status?.ocr_model_ready}
                onClick={() => void handleFullScreenFallback()}
              >
                <Eye size={13} />
                {t("gameOcr.fullScreenScan")}
              </button>
            </div>

            <div className="game-ocr-region-summary">
              <Monitor size={13} />
              <span>
                {savedMonitorLabel} · {Math.round(activeRegion.x * 100)}%,{Math.round(activeRegion.y * 100)}% ({Math.round(activeRegion.width * 100)}%×{Math.round(activeRegion.height * 100)}%)
              </span>
            </div>

            <div className="game-ocr-mode-tabs" role="group" aria-label={t("gameOcr.modeHint")}>
              <button
                type="button"
                className={`speaker-chip ${trackingMode === "fixed_hud" ? "active" : ""}`}
                disabled={busy}
                onClick={() => void handleTrackingMode("fixed_hud")}
              >
                <Monitor size={12} />
                {t("gameOcr.modeFixed")}
              </button>
              <button
                type="button"
                className={`speaker-chip ${trackingMode === "auto_track" ? "active" : ""}`}
                disabled={busy}
                onClick={() => void handleTrackingMode("auto_track")}
              >
                <Compass size={12} />
                {t("gameOcr.modeAutoTrack")}
              </button>
            </div>
            <p className="game-ocr-popover-desc">{t("gameOcr.modeHint")}</p>

            <div className="game-ocr-row">
              {REGION_PRESETS.map((preset) => (
                <button
                  key={preset.key}
                  type="button"
                  className="speaker-chip"
                  onClick={() => void applyRegionConfig(preset.region)}
                >
                  {t(`gameOcr.presets.${preset.key}`)}
                </button>
              ))}
              {status && (
                <select
                  className="timeline-reassign"
                  value={status.config.poll_interval_ms}
                  onChange={(e) => void applyPollMs(Number(e.target.value))}
                >
                  <option value={200}>200ms</option>
                  <option value={300}>300ms</option>
                  <option value={500}>500ms</option>
                  <option value={800}>800ms</option>
                </select>
              )}
            </div>

            {status && (
              <div className="game-ocr-stats">
                <div className="game-ocr-stat-card">
                  <span>{t("gameOcr.statOcrWins")}</span>
                  <strong>{status.ocr_wins}</strong>
                </div>
                <div className="game-ocr-stat-card">
                  <span>{t("gameOcr.statDedup")}</span>
                  <strong>{status.dedup_suppressed}</strong>
                </div>
                <div className="game-ocr-stat-card">
                  <span>{t("gameOcr.statLatency")}</span>
                  <strong>{status.last_ocr_ms !== null ? `${status.last_ocr_ms}ms` : "—"}</strong>
                </div>
              </div>
            )}

            {status?.last_text && (
              <div className="game-ocr-last-line" title={status.last_text}>
                OCR: {status.last_text}
              </div>
            )}
            {(feedback || status?.last_error) && (
              <div className="game-ocr-last-line">{feedback ?? status?.last_error}</div>
            )}
          </div>
        )}
      </div>

      {modalOpen && preview && createPortal(
        <div
          className="game-ocr-modal-backdrop"
          role="dialog"
          aria-modal="true"
          aria-label={t("gameOcr.modalTitle")}
          onPointerDown={(e) => {
            if (e.target === e.currentTarget) setModalOpen(false);
          }}
        >
          <div className="game-ocr-modal">
            <div className="game-ocr-modal-head">
              <div className="game-ocr-modal-title">
                <Camera size={16} />
                <strong>{t("gameOcr.modalTitle")}</strong>
                <span className="game-ocr-modal-hint">{t("gameOcr.dragHint")}</span>
              </div>
              <div className="game-ocr-row">
                <button
                  type="button"
                  className="secondary-button"
                  disabled={capturing}
                  onClick={() => void captureMonitorPreview(selectedMonitor, true)}
                >
                  <RefreshCw size={13} className={capturing ? "spin" : undefined} />
                  {t("gameOcr.recapture")}
                </button>
                <button
                  type="button"
                  className="secondary-button"
                  onClick={() => setModalOpen(false)}
                >
                  <X size={14} />
                </button>
              </div>
            </div>

            {preview.monitors.length > 0 && (
              <div className="game-ocr-monitor-tabs" role="tablist" aria-label={t("gameOcr.monitorTabs")}>
                {preview.monitors.map((mon) => {
                  const active = mon.index === selectedMonitor;
                  return (
                    <button
                      key={mon.index}
                      type="button"
                      role="tab"
                      aria-selected={active}
                      disabled={capturing}
                      className={`game-ocr-monitor-tab ${active ? "active" : ""}`}
                      onClick={() => void captureMonitorPreview(mon.index, true)}
                    >
                      <Monitor size={13} />
                      <span>
                        {t("gameOcr.monitorLabel", { index: mon.index + 1 })}
                        {mon.is_primary ? ` (${t("gameOcr.primaryTag")})` : ""}
                        {` · ${mon.width}×${mon.height}`}
                      </span>
                    </button>
                  );
                })}
              </div>
            )}

            <div className="game-ocr-modal-canvas">
              <div
                ref={stageRef}
                className="game-ocr-modal-stage"
                onPointerDown={(e) => {
                  if (e.button !== 0) return;
                  e.preventDefault();
                  e.currentTarget.setPointerCapture(e.pointerId);
                  const pt = relPoint(e.clientX, e.clientY);
                  setDragStart(pt);
                  setDraftRegion(clampRegion({ x: pt.x, y: pt.y, width: 0.04, height: 0.03 }));
                }}
                onPointerMove={(e) => {
                  if (!dragStart) return;
                  e.preventDefault();
                  const pt = relPoint(e.clientX, e.clientY);
                  const x = Math.min(dragStart.x, pt.x);
                  const y = Math.min(dragStart.y, pt.y);
                  const width = Math.max(0.04, Math.abs(pt.x - dragStart.x));
                  const height = Math.max(0.03, Math.abs(pt.y - dragStart.y));
                  setDraftRegion(clampRegion({ x, y, width, height }));
                }}
                onPointerUp={(e) => {
                  if (dragStart) {
                    if (e.currentTarget.hasPointerCapture(e.pointerId)) {
                      e.currentTarget.releasePointerCapture(e.pointerId);
                    }
                    setDragStart(null);
                  }
                }}
                onPointerCancel={() => setDragStart(null)}
              >
                {previewBlobUrl && (
                  <img
                    src={previewBlobUrl}
                    alt={t("gameOcr.modalTitle")}
                    draggable={false}
                    onError={() => setModalTestResult("Preview image failed to render; try re-capturing.")}
                  />
                )}
                <div
                  className="game-ocr-roi-box"
                  style={{
                    left: `${draftRegion.x * 100}%`,
                    top: `${draftRegion.y * 100}%`,
                    width: `${draftRegion.width * 100}%`,
                    height: `${draftRegion.height * 100}%`,
                  }}
                >
                  <span className="game-ocr-roi-badge">
                    {pxW}×{pxH} px
                  </span>
                </div>
              </div>
            </div>

            {modalTestResult && (
              <div className="game-ocr-test-result" role="status">
                {modalTestResult}
              </div>
            )}

            <div className="game-ocr-modal-foot">
              <div className="game-ocr-row">
                {REGION_PRESETS.map((preset) => (
                  <button
                    key={preset.key}
                    type="button"
                    className="speaker-chip"
                    onClick={() => setDraftRegion(preset.region)}
                  >
                    {t(`gameOcr.presets.${preset.key}`)}
                  </button>
                ))}
              </div>
              <div className="game-ocr-row">
                <button
                  type="button"
                  className="secondary-button"
                  disabled={testingBox || capturing || !status?.ocr_model_ready}
                  onClick={() => void handleTestModalBox()}
                >
                  <FlaskConical size={13} />
                  {testingBox ? t("gameOcr.testingBox") : t("gameOcr.testBox")}
                </button>
                <button
                  type="button"
                  className="secondary-button"
                  onClick={() => setModalOpen(false)}
                >
                  {t("common.cancel")}
                </button>
                <button
                  type="button"
                  className="primary-button"
                  disabled={busy}
                  onClick={() => void handleSaveModalRegion()}
                >
                  <Check size={14} />
                  {t("gameOcr.saveRegion")}
                </button>
              </div>
            </div>
          </div>
        </div>,
        document.body,
      )}
    </div>
  );
}
