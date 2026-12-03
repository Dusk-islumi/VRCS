import { Eye, Mic, Radar, Shrink, Square } from "lucide-react";
import { useTranslation } from "react-i18next";

export function ModWindowCompactButton({ onCompact }: { onCompact: () => void }) {
  const { t } = useTranslation();
  return (
    <button
      type="button"
      className="window-compact-button"
      data-tauri-drag-region="false"
      aria-label={t("navigation.compact")}
      data-tooltip={t("navigation.compact")}
      onClick={onCompact}
    >
      <Shrink size={15} strokeWidth={1.8} />
    </button>
  );
}

export function ModTopCaptureControls({
  running,
  captureDisabled,
  captureReason,
  onCapture,
  networkCaptureVisible = false,
  networkCaptureRunning = false,
  networkCaptureDisabled = false,
  onNetworkCapture,
  onVision,
  visionDisabled = false,
}: {
  running: boolean;
  captureDisabled: boolean;
  captureReason?: string | null;
  onCapture: () => void;
  networkCaptureVisible?: boolean;
  networkCaptureRunning?: boolean;
  networkCaptureDisabled?: boolean;
  onNetworkCapture?: () => void;
  onVision?: () => void;
  visionDisabled?: boolean;
}) {
  const { t } = useTranslation();
  const captureLabel = t(running ? "capture.stop" : "capture.start");
  const captureTooltip = !running && captureReason ? t(captureReason) : captureLabel;
  const networkLabel = t(networkCaptureRunning ? "capture.networkStop" : "capture.networkStart");

  return (
    <div className="mod-top-capture-controls">
      {onVision && (
        <button
          type="button"
          className="mod-top-secondary-btn"
          disabled={visionDisabled}
          aria-label={t("visionWindow.title")}
          data-tooltip={t("visionWindow.title")}
          onClick={onVision}
        >
          <Eye size={16} strokeWidth={1.8} />
        </button>
      )}
      {networkCaptureVisible && onNetworkCapture && (
        <button
          type="button"
          className={`mod-top-secondary-btn ${networkCaptureRunning ? "active" : ""}`}
          disabled={networkCaptureDisabled}
          aria-label={networkLabel}
          aria-pressed={networkCaptureRunning}
          data-tooltip={networkLabel}
          onClick={onNetworkCapture}
        >
          <Radar size={16} strokeWidth={1.8} />
        </button>
      )}
      <span className="mod-top-capture-frame">
        <button
          type="button"
          className={`mod-top-capture-btn ${running ? "running" : ""}`}
          disabled={captureDisabled}
          aria-label={captureLabel}
          aria-pressed={running}
          data-tooltip={captureTooltip}
          onClick={onCapture}
        >
          {running ? <Square size={17} strokeWidth={2} /> : <Mic size={20} strokeWidth={2} />}
        </button>
      </span>
    </div>
  );
}
