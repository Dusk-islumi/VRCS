import { invoke, isTauri } from "@tauri-apps/api/core";
import {
  Check,
  ChevronDown,
  ExternalLink,
  GripVertical,
  Keyboard,
  Layers,
  Mic,
  Monitor,
  RadioTower,
  RotateCcw,
  Route,
  ScanText,
  Send,
  SlidersHorizontal,
  Trash2,
  Users,
  Volume2,
} from "lucide-react";
import {
  useCallback,
  useEffect,
  useId,
  useRef,
  useState,
  type MouseEvent,
  type PointerEvent as ReactPointerEvent,
} from "react";
import { createPortal } from "react-dom";
import { useTranslation } from "react-i18next";

import { playerAudioTrackEnabled } from "../../capture/vrchat-network";
import { isValidChatboxCustomFormat } from "../../chatbox/chatbox";
import { useHealthSelector } from "../../core-client/health-store";
import type { Health } from "../../core-client/types";
import { integrationsApi } from "../../integrations/api";
import type {
  OscInboundRuntimeStatus,
  OscInboundSettings,
  UniTextSettings,
  UniTextTier,
} from "../../integrations/types";
import { PreferenceToggle, Select } from "../../settings/SettingsControls";
import { SettingsDisclosure } from "../../settings/components/SettingsDisclosure";
import type { ApplySettings, SaveState } from "../../settings/settings-types";
import type { Settings } from "../../settings/types";
import { speakersApi, type SpeakerProfileSummary } from "../speakers/api";
import {
  applyOscUnifiedSendFormat,
  computeDragSlotShift,
  DEFAULT_OSC_HOLD_SECONDS,
  DEFAULT_OSC_PRIORITY_ORDER,
  deriveUnitextCoarseGates,
  MAX_OSC_HOLD_SECONDS,
  moveOscPriorityChannel,
  moveOscPriorityToIndex,
  normalizeOscRelaySettings,
  oscRelayApi,
  resolveOscUnifiedSendFormat,
  toggleChatboxRelaySource,
  toggleUnitextRoutingSource,
  validateUnitextEnable,
  validateVrchatPort,
  type OscRelaySettings,
  type OscSourceChannel,
  type OscUnifiedSendFormat,
  type VrchatPortContext,
  type VrchatPortError,
} from "./osc-relay-api";

const UNITEXT_REPOSITORY_URL = "https://github.com/Dreaminko/UniText";

const DEFAULT_INBOUND: OscInboundSettings = {
  enabled: false,
  port: 9002,
  intercept_chatbox_input: true,
  forward_unmatched: true,
};

function isOscInboundStatusEqual(
  previous: OscInboundRuntimeStatus | undefined,
  next: OscInboundRuntimeStatus | undefined,
): boolean {
  if (previous === next) return true;
  if (!previous || !next) return false;
  return (
    previous.enabled === next.enabled
    && previous.state === next.state
    && previous.listen_address === next.listen_address
    && previous.received_packets === next.received_packets
    && previous.intercepted_chatbox_messages === next.intercepted_chatbox_messages
    && previous.forwarded_packets === next.forwarded_packets
    && previous.last_error === next.last_error
  );
}

function extractHostPrefix(endpoint?: string | null): string {
  if (!endpoint) return "127.0.0.1";
  const lastColon = endpoint.lastIndexOf(":");
  if (lastColon <= 0) return "127.0.0.1";
  return endpoint.slice(0, lastColon) || "127.0.0.1";
}

function InlinePortEndpoint({
  host,
  portId,
  label,
  value,
  error,
  errorId,
  onChange,
  onCommit,
}: {
  host: string;
  portId: "osc" | "unitext" | "inbound";
  label: string;
  value: string;
  error: string;
  errorId: string;
  onChange: (next: string) => void;
  onCommit: () => void;
}) {
  return (
    <span className="mod-hub-inline-endpoint">
      <span className="mod-hub-inline-host">{host}:</span>
      <input
        type="text"
        inputMode="numeric"
        className={`mod-hub-inline-port${error ? " is-invalid" : ""}`}
        data-inline-port={portId}
        aria-label={label}
        value={value}
        aria-invalid={Boolean(error)}
        aria-describedby={error ? errorId : undefined}
        onChange={(event) => onChange(event.target.value.replace(/\D/g, "").slice(0, 5))}
        onBlur={onCommit}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            event.currentTarget.blur();
          }
        }}
      />
    </span>
  );
}

function OscInboundLiveStatus({
  inbound,
  fallbackRuntime,
  oscEnabled,
  unitextEnabled,
  oscPort,
  portText,
  portError,
  onPortChange,
  onPortCommit,
}: {
  inbound: OscInboundSettings;
  fallbackRuntime: OscInboundRuntimeStatus | undefined;
  oscEnabled: boolean;
  unitextEnabled: boolean;
  oscPort: number;
  portText: string;
  portError: string;
  onPortChange: (next: string) => void;
  onPortCommit: () => void;
}) {
  const { t } = useTranslation();
  const liveRuntime =
    useHealthSelector((health) => health?.osc_inbound, isOscInboundStatusEqual)
    ?? fallbackRuntime;

  const state = !inbound.enabled
    ? "disabled"
    : liveRuntime?.state === "error"
      ? "error"
      : "ready";
  const statusKey = !inbound.enabled
    ? "disabled"
    : liveRuntime?.state === "error"
      ? "error"
      : "listening";
  const statusTitle = t(`settings.oscInbound.status.${statusKey}`);
  const outputUnavailable = inbound.intercept_chatbox_input && !oscEnabled && !unitextEnabled;
  const statusDetail =
    liveRuntime?.last_error
    || (outputUnavailable ? t("settings.oscInbound.outputRequiredHint") : null)
    || (liveRuntime && liveRuntime.received_packets > 0
      ? t("settings.oscInbound.stats", {
          intercepted: liveRuntime.intercepted_chatbox_messages,
          forwarded: liveRuntime.forwarded_packets,
        })
      : inbound.enabled && inbound.forward_unmatched
        ? t("settings.oscInbound.statusHint", { port: oscPort })
        : null);

  return (
    <div className="mod-hub-status-block">
      <div className={`osc-connection mod-hub-inbound-status ${state}`} aria-live="polite">
        <span className="osc-connection-dot" aria-hidden="true" />
        <div>
          <strong>{statusTitle}</strong>
          {statusDetail && statusDetail !== statusTitle && <p>{statusDetail}</p>}
        </div>
        <InlinePortEndpoint
          host={extractHostPrefix(liveRuntime?.listen_address)}
          portId="inbound"
          label={t("settings.oscInbound.listenPort")}
          value={portText}
          error={portError}
          errorId="hub-inbound-port-help"
          onChange={onPortChange}
          onCommit={onPortCommit}
        />
      </div>
      {portError && (
        <small id="hub-inbound-port-help" className="error mod-hub-port-error">
          {portError}
        </small>
      )}
    </div>
  );
}

export function ModVrchatOutputHub({
  draft,
  health,
  saveState,
  applySettings,
  onTestOsc,
}: {
  draft: Settings;
  health: Health | null;
  saveState: SaveState;
  applySettings: ApplySettings;
  onTestOsc: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const oscAdvancedId = useId();
  const unitextAdvancedId = useId();
  const inbound = draft.osc.inbound ?? DEFAULT_INBOUND;
  const oscEnabled = draft.osc.enabled;
  const unitextEnabled = draft.unitext.enabled;
  const anySinkEnabled = oscEnabled || unitextEnabled;
  const playerAudioEnabled = playerAudioTrackEnabled(draft);

  // Relay + UniText fine-grained routing state (SQLite via /api/osc/relay)
  const [relay, setRelay] = useState<OscRelaySettings>(() => normalizeOscRelaySettings());
  const relayRef = useRef<OscRelaySettings>(relay);
  relayRef.current = relay;
  const writeSeqRef = useRef(0);
  const [loaded, setLoaded] = useState(false);
  const [profiles, setProfiles] = useState<SpeakerProfileSummary[]>([]);
  const [prefixDraft, setPrefixDraft] = useState("[世界]");
  const [holdDrafts, setHoldDrafts] = useState<Record<OscSourceChannel, string>>(() => ({
    manual: String(DEFAULT_OSC_HOLD_SECONDS.manual),
    osc_inbound: String(DEFAULT_OSC_HOLD_SECONDS.osc_inbound),
    microphone: String(DEFAULT_OSC_HOLD_SECONDS.microphone),
    world: String(DEFAULT_OSC_HOLD_SECONDS.world),
    player: String(DEFAULT_OSC_HOLD_SECONDS.player),
  }));
  const [relayFeedback, setRelayFeedback] = useState<string | null>(null);

  // Sink action states
  const [oscTesting, setOscTesting] = useState(false);
  const [oscMessage, setOscMessage] = useState("");
  const [oscTestFailed, setOscTestFailed] = useState(false);
  const [unitextBusyAction, setUnitextBusyAction] = useState<"test" | "clear" | null>(null);
  const [unitextFeedback, setUnitextFeedback] = useState("");

  // Per-sink advanced disclosures (collapsed by default, owned by each sink)
  const [oscAdvancedOpen, setOscAdvancedOpen] = useState(false);
  const [unitextAdvancedOpen, setUnitextAdvancedOpen] = useState(false);

  // Pointer-event drag-to-reorder state for the 5 source rows (Tauri WebView2 safe, live neighbor glide)
  const matrixRef = useRef<HTMLDivElement | null>(null);
  const sourceDragRef = useRef<{
    channel: OscSourceChannel;
    fromIndex: number;
    toIndex: number;
    x: number;
    y: number;
    width: number;
    shiftPx: number;
  } | null>(null);
  const dragCleanupRef = useRef<(() => void) | null>(null);
  const [sourceDrag, setSourceDrag] = useState<{
    channel: OscSourceChannel;
    fromIndex: number;
    toIndex: number;
    x: number;
    y: number;
    width: number;
    shiftPx: number;
  } | null>(null);

  useEffect(() => () => {
    dragCleanupRef.current?.();
    dragCleanupRef.current = null;
  }, []);

  // Input drafts & validation
  const oscMessageFormat = draft.osc.message_format ?? "original_newline_translation";
  const [customFormatText, setCustomFormatText] = useState(draft.osc.custom_format ?? "");
  const [customFormatError, setCustomFormatError] = useState("");
  const [oscPortText, setOscPortText] = useState(String(draft.osc.port));
  const [oscPortError, setOscPortError] = useState("");
  const [unitextPortText, setUnitextPortText] = useState(String(draft.unitext.port));
  const [unitextPortError, setUnitextPortError] = useState("");
  const [inboundPortText, setInboundPortText] = useState(String(inbound.port));
  const [inboundPortError, setInboundPortError] = useState("");
  const [intervalText, setIntervalText] = useState(String(draft.unitext.interval_ms));
  const [intervalError, setIntervalError] = useState("");
  const [clearAfterText, setClearAfterText] = useState(String(draft.unitext.clear_after_seconds));
  const [clearAfterError, setClearAfterError] = useState("");

  const portContext: VrchatPortContext = {
    oscPort: draft.osc.port,
    unitextEnabled: draft.unitext.enabled,
    unitextPort: draft.unitext.port,
    inboundEnabled: inbound.enabled,
    inboundPort: inbound.port,
  };

  const formatPortError = (error: VrchatPortError | null): string => {
    if (!error) return "";
    if (error === "invalid_port") return t("settings.osc.invalidPort");
    if (error === "conflict_osc") return t("settings.oscInbound.portConflictOsc");
    return t("settings.oscInbound.portConflictUniText");
  };

  const syncFromRelay = useCallback((raw?: Partial<OscRelaySettings> | null) => {
    const normalized = normalizeOscRelaySettings(raw);
    relayRef.current = normalized;
    setRelay(normalized);
    setPrefixDraft(normalized.world_prefix);
    setHoldDrafts({
      manual: String(normalized.hold_seconds.manual),
      osc_inbound: String(normalized.hold_seconds.osc_inbound),
      microphone: String(normalized.hold_seconds.microphone),
      world: String(normalized.hold_seconds.world),
      player: String(normalized.hold_seconds.player),
    });
  }, []);

  useEffect(() => {
    let cancelled = false;
    void Promise.all([
      oscRelayApi.get(),
      speakersApi.list().catch(() => ({ profiles: [] as SpeakerProfileSummary[] })),
    ])
      .then(([relayRes, speakersRes]) => {
        if (cancelled) return;
        syncFromRelay(relayRes.settings);
        setProfiles(speakersRes.profiles ?? []);
        setLoaded(true);
      })
      .catch(() => {
        if (!cancelled) setLoaded(true);
      });
    return () => {
      cancelled = true;
    };
  }, [syncFromRelay]);

  useEffect(() => {
    setOscPortText(String(draft.osc.port));
    setOscPortError("");
  }, [draft.osc.port, inbound.enabled, inbound.port]);

  useEffect(() => {
    setUnitextPortText(String(draft.unitext.port));
    setUnitextPortError("");
  }, [draft.unitext.port, inbound.enabled, inbound.port]);

  useEffect(() => {
    setInboundPortText(String(inbound.port));
    setInboundPortError("");
  }, [inbound.port, draft.osc.port, draft.unitext.enabled, draft.unitext.port]);

  useEffect(() => {
    setCustomFormatText(draft.osc.custom_format ?? "");
    setCustomFormatError("");
  }, [draft.osc.custom_format, oscMessageFormat]);

  useEffect(() => {
    setIntervalText(String(draft.unitext.interval_ms));
    setIntervalError("");
  }, [draft.unitext.interval_ms]);

  useEffect(() => {
    setClearAfterText(String(draft.unitext.clear_after_seconds));
    setClearAfterError("");
  }, [draft.unitext.clear_after_seconds]);

  useEffect(() => {
    if (!draft.osc.enabled) {
      setOscTestFailed(false);
      setOscMessage("");
      setOscAdvancedOpen(false);
    }
  }, [draft.osc.enabled]);

  useEffect(() => {
    if (!draft.unitext.enabled) {
      setUnitextAdvancedOpen(false);
    }
  }, [draft.unitext.enabled]);

  const updateOsc = (patch: Partial<Settings["osc"]>) => {
    applySettings((current) => ({
      ...current,
      osc: { ...current.osc, ...patch },
    }));
  };

  const updateUniText = (patch: Partial<UniTextSettings>) => {
    applySettings((current) => ({
      ...current,
      unitext: { ...current.unitext, ...patch },
    }));
  };

  const updateOscInbound = (patch: Partial<OscInboundSettings>) => {
    applySettings((current) => ({
      ...current,
      osc: {
        ...current.osc,
        inbound: {
          ...DEFAULT_INBOUND,
          ...current.osc.inbound,
          ...patch,
        },
      },
    }));
  };

  const persistRelay = (
    updater: (current: OscRelaySettings) => OscRelaySettings,
    options?: { syncUnitextCoarse?: boolean },
  ) => {
    const normalized = normalizeOscRelaySettings(updater(relayRef.current));
    const seq = ++writeSeqRef.current;
    relayRef.current = normalized;
    setRelay(normalized);
    setPrefixDraft(normalized.world_prefix);
    setHoldDrafts({
      manual: String(normalized.hold_seconds.manual),
      osc_inbound: String(normalized.hold_seconds.osc_inbound),
      microphone: String(normalized.hold_seconds.microphone),
      world: String(normalized.hold_seconds.world),
      player: String(normalized.hold_seconds.player),
    });
    setRelayFeedback(null);

    if (options?.syncUnitextCoarse) {
      const gates = deriveUnitextCoarseGates(normalized.unitext);
      if (
        gates.include_microphone !== draft.unitext.include_microphone
        || gates.include_speaker !== draft.unitext.include_speaker
      ) {
        updateUniText(gates);
      }
    }

    void oscRelayApi
      .update(normalized)
      .then((updated) => {
        if (seq === writeSeqRef.current) {
          syncFromRelay(updated.settings);
        }
      })
      .catch((reason) => {
        if (seq === writeSeqRef.current) {
          setRelayFeedback(reason instanceof Error ? reason.message : String(reason));
        }
      });
  };

  const handleTestOsc = async () => {
    setOscTesting(true);
    setOscMessage("");
    setOscTestFailed(false);
    try {
      await onTestOsc();
      setOscMessage(t("settings.osc.testQueued"));
    } catch {
      setOscTestFailed(true);
      setOscMessage(t("settings.osc.testFailed"));
    } finally {
      setOscTesting(false);
    }
  };

  const handleTestUnitext = async () => {
    setUnitextBusyAction("test");
    setUnitextFeedback("");
    try {
      await integrationsApi.testUniText();
      setUnitextFeedback(t("settings.unitext.testQueued"));
    } catch {
      setUnitextFeedback(t("settings.unitext.testFailed"));
    } finally {
      setUnitextBusyAction(null);
    }
  };

  const handleClearUnitext = async () => {
    setUnitextBusyAction("clear");
    setUnitextFeedback("");
    try {
      await integrationsApi.clearUniText();
      setUnitextFeedback(t("settings.unitext.cleared"));
    } catch {
      setUnitextFeedback(t("settings.unitext.clearFailed"));
    } finally {
      setUnitextBusyAction(null);
    }
  };

  const openUnitextRepository = (event: MouseEvent<HTMLAnchorElement>) => {
    if (!isTauri()) return;
    event.preventDefault();
    void invoke("open_project_link", { target: UNITEXT_REPOSITORY_URL }).catch((error) => {
      console.error("Failed to open UniText repository", error);
    });
  };

  const handleToggleUnitext = (enabled: boolean) => {
    if (enabled) {
      const error = validateUnitextEnable(portContext);
      if (error) {
        setUnitextPortError(formatPortError(error));
        return;
      }
    }
    setUnitextPortError("");
    updateUniText({ enabled });
  };

  const handleToggleInbound = (enabled: boolean) => {
    if (enabled) {
      const error = validateVrchatPort("inbound", inbound.port, portContext);
      if (error) {
        setInboundPortError(formatPortError(error));
        return false;
      }
    }
    setInboundPortError("");
    updateOscInbound({ enabled });
    return true;
  };

  const handleSharedMuteSync = (mute_sync_enabled: boolean) => {
    applySettings((current) => ({
      ...current,
      osc: { ...current.osc, mute_sync_enabled },
      unitext: { ...current.unitext, mute_sync_enabled },
    }));
  };

  const handleToggleInboundOscPill = () => {
    if (!inbound.enabled) {
      if (!handleToggleInbound(true)) return;
      persistRelay((current) => ({
        ...current,
        include_osc_inbound: true,
        unitext: {
          ...current.unitext,
          include_osc_inbound: bothSinks ? false : current.unitext.include_osc_inbound,
        },
      }));
      return;
    }
    const nextOsc = !relay.include_osc_inbound;
    const unitextStaysOn = unitextEnabled && relay.unitext.include_osc_inbound;
    if (!nextOsc && !unitextStaysOn) {
      handleToggleInbound(false);
    }
    persistRelay((current) => ({
      ...current,
      include_osc_inbound: nextOsc,
    }));
  };

  const handleToggleInboundUnitextPill = () => {
    if (!inbound.enabled) {
      if (!handleToggleInbound(true)) return;
      persistRelay((current) => ({
        ...current,
        include_osc_inbound: bothSinks ? false : current.include_osc_inbound,
        unitext: { ...current.unitext, include_osc_inbound: true },
      }));
      return;
    }
    const nextUnitext = !relay.unitext.include_osc_inbound;
    const oscStaysOn = oscEnabled && relay.include_osc_inbound;
    if (!nextUnitext && !oscStaysOn) {
      handleToggleInbound(false);
    }
    persistRelay((current) => ({
      ...current,
      unitext: { ...current.unitext, include_osc_inbound: nextUnitext },
    }));
  };

  const startSourceDrag = (
    channel: OscSourceChannel,
    event: ReactPointerEvent<HTMLElement>,
  ) => {
    if (!oscEnabled || event.button !== 0) return;
    if (
      event.target instanceof Element
      && event.target.closest("button:not([data-source-drag-handle]), input, label, a, select, textarea")
    ) {
      return;
    }
    const container = matrixRef.current;
    if (!container) return;
    const slotEls = Array.from(container.querySelectorAll<HTMLElement>("[data-source-slot]"));
    const fromIndex = relayRef.current.priority_order.indexOf(channel);
    if (fromIndex < 0 || fromIndex >= slotEls.length) return;

    const slotMetrics = slotEls.map((el) => {
      const r = el.getBoundingClientRect();
      return { top: r.top, height: r.height, midY: r.top + r.height / 2 };
    });
    const rect = event.currentTarget.getBoundingClientRect();
    const shiftPx =
      slotMetrics.length >= 2
        ? Math.max(1, slotMetrics[1].top - slotMetrics[0].top)
        : Math.max(1, rect.height);
    const startX = event.clientX;
    const startY = event.clientY;
    const offsetY = startY - rect.top;
    const baseLeft = rect.left;
    const width = rect.width;
    const height = rect.height;
    let dragging = false;

    dragCleanupRef.current?.();

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      if (typeof document !== "undefined") {
        document.body.classList?.remove("mod-hub-dragging-cursor");
      }
      dragCleanupRef.current = null;
    };

    const resolveTargetIndex = (dragCenterY: number): number => {
      if (dragCenterY < slotMetrics[fromIndex].midY) {
        for (let i = 0; i < fromIndex; i += 1) {
          if (dragCenterY < slotMetrics[i].midY) return i;
        }
        return fromIndex;
      }
      for (let i = slotMetrics.length - 1; i > fromIndex; i -= 1) {
        if (dragCenterY > slotMetrics[i].midY) return i;
      }
      return fromIndex;
    };

    const onMove = (moveEvent: PointerEvent) => {
      if (!dragging) {
        if (Math.hypot(moveEvent.clientX - startX, moveEvent.clientY - startY) < 4) return;
        dragging = true;
        if (typeof document !== "undefined") {
          document.body.classList?.add("mod-hub-dragging-cursor");
        }
      }
      const dragY = moveEvent.clientY - offsetY;
      const dx = Math.max(-14, Math.min(14, (moveEvent.clientX - startX) * 0.18));
      const next = {
        channel,
        fromIndex,
        toIndex: resolveTargetIndex(dragY + height / 2),
        x: baseLeft + dx,
        y: dragY,
        width,
        shiftPx,
      };
      sourceDragRef.current = next;
      setSourceDrag(next);
    };

    const onUp = () => {
      cleanup();
      const finished = sourceDragRef.current;
      sourceDragRef.current = null;
      setSourceDrag(null);
      if (dragging && finished && finished.toIndex !== finished.fromIndex) {
        persistRelay((current) => ({
          ...current,
          priority_order: moveOscPriorityToIndex(
            current.priority_order,
            finished.channel,
            finished.toIndex,
          ),
        }));
      }
    };

    const onCancel = () => {
      cleanup();
      sourceDragRef.current = null;
      setSourceDrag(null);
    };

    dragCleanupRef.current = cleanup;
    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
  };

  const renderSourceIcon = (channel: OscSourceChannel) => {
    switch (channel) {
      case "manual":
        return <Keyboard size={14} />;
      case "osc_inbound":
        return <Route size={14} />;
      case "microphone":
        return <Mic size={14} />;
      case "world":
        return <Volume2 size={14} />;
      case "player":
        return <Users size={14} />;
    }
  };

  const handleToggleWorldSub = (sub: "world_audio" | "game_ocr") => {
    persistRelay(
      (current) => {
        const next = { ...current, unitext: { ...current.unitext } };
        const currentlyOn =
          (oscEnabled && current.enabled
            ? sub === "world_audio"
              ? current.include_world_audio
              : current.include_game_ocr
            : false)
          || (unitextEnabled && draft.unitext.include_speaker
            ? sub === "world_audio"
              ? current.unitext.include_world_audio
              : current.unitext.include_game_ocr
            : false);
        const target = !currentlyOn;
        if (oscEnabled && current.enabled && (current.include_world_audio || current.include_game_ocr)) {
          if (sub === "world_audio") next.include_world_audio = target;
          else next.include_game_ocr = target;
          if (!next.include_world_audio && !next.include_game_ocr && !next.include_player_voices) {
            next.enabled = false;
          }
        }
        if (
          unitextEnabled
          && draft.unitext.include_speaker
          && (current.unitext.include_world_audio || current.unitext.include_game_ocr)
        ) {
          if (sub === "world_audio") next.unitext.include_world_audio = target;
          else next.unitext.include_game_ocr = target;
        }
        return next;
      },
      { syncUnitextCoarse: unitextEnabled },
    );
  };

  const toggleAllowedProfile = (profileId: string) => {
    persistRelay((current) => {
      const next = new Set(current.allowed_profile_ids);
      if (next.has(profileId)) next.delete(profileId);
      else next.add(profileId);
      return { ...current, allowed_profile_ids: Array.from(next) };
    });
  };

  const commitOscPort = () => {
    const port = Number(oscPortText);
    const error = validateVrchatPort("osc", port, portContext);
    if (error) {
      setOscPortError(formatPortError(error));
      return;
    }
    setOscPortError("");
    if (port !== draft.osc.port) updateOsc({ port });
  };

  const commitUnitextPort = () => {
    const port = Number(unitextPortText);
    const error = validateVrchatPort("unitext", port, portContext);
    if (error) {
      setUnitextPortError(formatPortError(error));
      return;
    }
    setUnitextPortError("");
    if (port !== draft.unitext.port) updateUniText({ port });
  };

  const commitInboundPort = () => {
    const port = Number(inboundPortText);
    const error = validateVrchatPort("inbound", port, portContext);
    if (error) {
      setInboundPortError(formatPortError(error));
      return;
    }
    setInboundPortError("");
    if (port !== inbound.port) updateOscInbound({ port });
  };

  const commitCustomFormat = () => {
    if (!isValidChatboxCustomFormat(customFormatText)) {
      setCustomFormatError(t("chatbox.invalidCustomFormat"));
      return;
    }
    setCustomFormatError("");
    if (customFormatText === (draft.osc.custom_format ?? "")) return;
    updateOsc({ message_format: "custom", custom_format: customFormatText });
  };

  const commitInterval = () => {
    const interval_ms = Number(intervalText);
    if (!Number.isInteger(interval_ms) || interval_ms < 80 || interval_ms > 500) {
      setIntervalError(t("settings.unitext.invalidInterval"));
      return;
    }
    setIntervalError("");
    if (interval_ms !== draft.unitext.interval_ms) updateUniText({ interval_ms });
  };

  const commitClearAfter = () => {
    const clear_after_seconds = Number(clearAfterText);
    if (
      !Number.isInteger(clear_after_seconds)
      || clear_after_seconds < 0
      || clear_after_seconds > 300
    ) {
      setClearAfterError(t("settings.unitext.invalidClearAfter"));
      return;
    }
    setClearAfterError("");
    if (clear_after_seconds !== draft.unitext.clear_after_seconds) {
      updateUniText({ clear_after_seconds });
    }
  };

  const commitHoldSeconds = (channel: OscSourceChannel) => {
    const raw = holdDrafts[channel]?.trim() ?? "";
    const parsed = raw === "" ? 0 : Number(raw);
    const clamped = Number.isFinite(parsed)
      ? Math.max(0, Math.min(MAX_OSC_HOLD_SECONDS, Math.round(parsed)))
      : relay.hold_seconds[channel];
    setHoldDrafts((prev) => ({ ...prev, [channel]: String(clamped) }));
    if (clamped === relay.hold_seconds[channel]) return;
    persistRelay((current) => ({
      ...current,
      hold_seconds: { ...current.hold_seconds, [channel]: clamped },
    }));
  };

  const moveChannel = (channel: OscSourceChannel, delta: -1 | 1) => {
    persistRelay((current) => ({
      ...current,
      priority_order: moveOscPriorityChannel(current.priority_order, channel, delta),
    }));
  };

  const resetScheduleDefaults = () => {
    persistRelay((current) => ({
      ...current,
      priority_order: [...DEFAULT_OSC_PRIORITY_ORDER],
      hold_seconds: { ...DEFAULT_OSC_HOLD_SECONDS },
    }));
  };

  // Sink runtime statuses
  const oscRuntime = health?.osc;
  const oscState = !oscEnabled
    ? "disabled"
    : oscTestFailed || oscRuntime?.status === "error"
      ? "error"
      : "ready";
  const oscStatusKey =
    oscState === "error"
      ? "error"
      : oscRuntime?.send_gate === "blocked_vrchat_muted"
        ? "muted"
        : oscRuntime?.send_gate === "blocked_mute_unknown"
          ? "unknown"
          : oscState;
  const oscStatusDetail =
    oscRuntime?.last_error
    || (oscRuntime?.send_gate === "blocked_mute_unknown"
      ? health?.vrchat_mute_sync?.last_error
      : null)
    || oscMessage
    || (oscEnabled ? t(`settings.osc.status.${oscStatusKey}`) : t("settings.osc.status.disabled"));

  const unitextRuntime = health?.unitext;
  const unitextStatusKey = !unitextEnabled
    ? "disabled"
    : unitextRuntime?.status ?? "discovering";
  const unitextState =
    unitextStatusKey === "error"
      ? "error"
      : unitextStatusKey === "ready"
        ? "ready"
        : "disabled";
  const unitextActiveTierLabel = unitextRuntime?.active_tier
    ? t(`settings.unitext.tiers.${unitextRuntime.active_tier}`)
    : null;
  const unitextStatusDetail =
    unitextRuntime?.last_error
    || unitextFeedback
    || unitextActiveTierLabel
    || t(`settings.unitext.status.${unitextStatusKey}`);

  const sharedMuteSyncChecked =
    oscEnabled && unitextEnabled
      ? draft.osc.mute_sync_enabled && draft.unitext.mute_sync_enabled
      : oscEnabled
        ? draft.osc.mute_sync_enabled
        : draft.unitext.mute_sync_enabled;

  const unitextCoarse = {
    includeMicrophone: draft.unitext.include_microphone,
    includeSpeaker: draft.unitext.include_speaker,
  };

  const oscWorldActive = oscEnabled && relay.enabled && (relay.include_world_audio || relay.include_game_ocr);
  const oscPlayerActive = oscEnabled && relay.enabled && relay.include_player_voices;
  const unitextMicActive = unitextEnabled && draft.unitext.include_microphone && relay.unitext.include_microphone;
  const unitextWorldActive =
    unitextEnabled
    && draft.unitext.include_speaker
    && (relay.unitext.include_world_audio || relay.unitext.include_game_ocr);
  const unitextPlayerActive =
    unitextEnabled
    && draft.unitext.include_speaker
    && relay.unitext.include_player_voices;

  const anyWorldActive = oscWorldActive || unitextWorldActive;
  const anyPlayerActive = oscPlayerActive || unitextPlayerActive;
  const worldAudioSubActive =
    (oscWorldActive && relay.include_world_audio)
    || (unitextWorldActive && relay.unitext.include_world_audio);
  const gameOcrSubActive =
    (oscWorldActive && relay.include_game_ocr)
    || (unitextWorldActive && relay.unitext.include_game_ocr);

  const sharedSkipUntranslated =
    oscEnabled && unitextEnabled
      ? relay.skip_untranslated_relay && relay.unitext.skip_untranslated
      : oscEnabled
        ? relay.skip_untranslated_relay
        : relay.unitext.skip_untranslated;
  const sharedVoiceprintFilter =
    oscEnabled && unitextEnabled
      ? relay.filter_vrc_players_by_voiceprint && relay.unitext.filter_vrc_players_by_voiceprint
      : oscEnabled
        ? relay.filter_vrc_players_by_voiceprint
        : relay.unitext.filter_vrc_players_by_voiceprint;

  const scheduleModified =
    relay.priority_order.some((ch, idx) => ch !== DEFAULT_OSC_PRIORITY_ORDER[idx])
    || DEFAULT_OSC_PRIORITY_ORDER.some(
      (ch) => relay.hold_seconds[ch] !== DEFAULT_OSC_HOLD_SECONDS[ch],
    );

  const oscUnifiedFormat = resolveOscUnifiedSendFormat(draft.osc, relay);
  const oscFormatIncludesOriginal = oscUnifiedFormat !== "translation_only" && oscUnifiedFormat !== "original_only";
  const showRelayTranslationOnlyToggle = (oscWorldActive || oscPlayerActive) && oscFormatIncludesOriginal;

  const handleOscUnifiedFormatChange = (nextFormat: OscUnifiedSendFormat) => {
    const { oscPatch, oscOriginalOnly } = applyOscUnifiedSendFormat(nextFormat);
    if (nextFormat === "custom" && !isValidChatboxCustomFormat(customFormatText)) {
      const nextCustom = "{original} / {translation}";
      setCustomFormatText(nextCustom);
      setCustomFormatError("");
      updateOsc({ ...oscPatch, custom_format: nextCustom });
    } else {
      setCustomFormatError("");
      updateOsc(oscPatch);
    }
    if (oscOriginalOnly !== relay.osc_original_only) {
      persistRelay((current) => ({ ...current, osc_original_only: oscOriginalOnly }));
    }
  };

  const bothSinks = oscEnabled && unitextEnabled;
  const oscStatusTitle = t(`settings.osc.status.${oscStatusKey}`);
  const oscActiveStatus = oscMessage || oscStatusTitle;
  const unitextStatusTitle = t(`settings.unitext.status.${unitextStatusKey}`);
  const unitextActiveStatus =
    unitextFeedback || unitextActiveTierLabel || unitextStatusTitle;
  const sharedScopeKey = bothSinks
    ? "modOsc.hub.sharedScopeBoth"
    : oscEnabled
      ? "modOsc.hub.sharedScopeOsc"
      : "modOsc.hub.sharedScopeUnitext";

  const getSourceControls = (channel: OscSourceChannel) => {
    switch (channel) {
      case "manual":
        return {
          oscActive: oscEnabled && relay.include_manual,
          onToggleOsc: () =>
            persistRelay((current) => toggleChatboxRelaySource(current, "manual")),
          unitextActive: unitextEnabled && relay.unitext.include_manual,
          onToggleUnitext: () =>
            persistRelay((current) => toggleUnitextRoutingSource(current, "manual")),
        };
      case "osc_inbound":
        return {
          oscActive: oscEnabled && inbound.enabled && relay.include_osc_inbound,
          onToggleOsc: handleToggleInboundOscPill,
          unitextActive: unitextEnabled && inbound.enabled && relay.unitext.include_osc_inbound,
          onToggleUnitext: handleToggleInboundUnitextPill,
        };
      case "microphone":
        return {
          oscActive: oscEnabled && relay.include_microphone,
          onToggleOsc: () =>
            persistRelay((current) => toggleChatboxRelaySource(current, "microphone")),
          unitextActive: unitextMicActive,
          onToggleUnitext: () =>
            persistRelay(
              (current) => toggleUnitextRoutingSource(current, "microphone", unitextCoarse),
              { syncUnitextCoarse: true },
            ),
        };
      case "world":
        return {
          oscActive: oscWorldActive,
          onToggleOsc: () =>
            persistRelay((current) => toggleChatboxRelaySource(current, "world")),
          unitextActive: unitextWorldActive,
          onToggleUnitext: () =>
            persistRelay(
              (current) => toggleUnitextRoutingSource(current, "world", unitextCoarse),
              { syncUnitextCoarse: true },
            ),
        };
      case "player":
        return {
          oscActive: oscPlayerActive,
          onToggleOsc: () =>
            persistRelay((current) => toggleChatboxRelaySource(current, "player")),
          unitextActive: unitextPlayerActive,
          onToggleUnitext: () =>
            persistRelay(
              (current) => toggleUnitextRoutingSource(current, "player", unitextCoarse),
              { syncUnitextCoarse: true },
            ),
        };
    }
  };

  return (
    <section
      className="connections-settings-group osc-section mod-vrchat-hub"
      aria-label={t("modOsc.hub.title")}
      data-vrchat-output-hub="true"
      data-relay-loaded={loaded ? "true" : "false"}
    >
      {/* Layer 1: Output Sinks (native flat rows, each owning its own Advanced disclosure) */}
      <div className="mod-hub-sinks" role="group" aria-label={t("modOsc.hub.sinksLabel")}>
        {/* Sink 1: OSC Chatbox */}
        <div className={`mod-hub-sink-block ${oscState}`} data-output-sink="osc">
          <div className="mod-hub-sink-row">
            <div className="mod-hub-sink-title-line">
              <RadioTower size={18} className="mod-hub-sink-icon" aria-hidden="true" />
              <h3>OSC Chatbox</h3>
              {oscEnabled && (
                <span className={`mod-hub-sink-status ${oscState}`}>
                  <span className="osc-connection-dot" aria-hidden="true" />
                  <span>{oscActiveStatus}</span>
                </span>
              )}
            </div>
            <div className="mod-hub-sink-actions">
              {oscEnabled && (
                <>
                  <button
                    className="secondary-button mod-hub-compact-btn"
                    type="button"
                    disabled={oscTesting || saveState === "saving"}
                    onClick={() => void handleTestOsc()}
                  >
                    <Send size={13} />
                    {oscTesting ? t("settings.osc.testing") : t("modOsc.hub.testShort")}
                  </button>
                  <button
                    type="button"
                    className={`secondary-button mod-hub-compact-btn mod-hub-adv-btn${oscAdvancedOpen ? " active" : ""}`}
                    data-sink-advanced-trigger="osc"
                    aria-expanded={oscAdvancedOpen}
                    aria-controls={oscAdvancedId}
                    onClick={() => setOscAdvancedOpen((open) => !open)}
                  >
                    <SlidersHorizontal size={13} aria-hidden="true" />
                    <span>{t("modOsc.hub.advancedShort")}</span>
                    <ChevronDown
                      size={13}
                      className={`mod-collapsible-chevron${oscAdvancedOpen ? " expanded" : ""}`}
                      aria-hidden="true"
                    />
                  </button>
                </>
              )}
              <PreferenceToggle
                title={t("settings.osc.enable")}
                hideLabel
                checked={oscEnabled}
                disabled={false}
                onChange={(enabled) => updateOsc({ enabled })}
              />
            </div>
          </div>

          <SettingsDisclosure open={oscEnabled && (oscAdvancedOpen || Boolean(oscPortError))}>
            <div
              id={oscAdvancedId}
              className="mod-hub-sink-advanced"
              data-sink-advanced="osc"
              data-expanded={oscAdvancedOpen || Boolean(oscPortError) ? "true" : "false"}
            >
              <div className="mod-hub-status-block">
                <div className={`osc-connection mod-hub-status-bar ${oscState}`} aria-live="polite">
                  <span className="osc-connection-dot" aria-hidden="true" />
                  <div>
                    <strong>{oscStatusTitle}</strong>
                    {oscStatusDetail && oscStatusDetail !== oscStatusTitle && <p>{oscStatusDetail}</p>}
                  </div>
                  <InlinePortEndpoint
                    host={extractHostPrefix(oscRuntime?.target)}
                    portId="osc"
                    label={t("settings.osc.port")}
                    value={oscPortText}
                    error={oscPortError}
                    errorId="hub-osc-port-help"
                    onChange={(next) => {
                      setOscPortText(next);
                      setOscPortError("");
                    }}
                    onCommit={commitOscPort}
                  />
                </div>
                {oscPortError && (
                  <small id="hub-osc-port-help" className="error mod-hub-port-error">
                    {oscPortError}
                  </small>
                )}
              </div>

              <div className="settings-toggle-list settings-feature-toggle mod-osc-toggles">
                {oscUnifiedFormat !== "original_only" && (
                  <div className="osc-strategy-setting">
                    <strong>{t("settings.osc.translationStrategy")}</strong>
                    <Select
                      label={t("settings.osc.translationStrategy")}
                      hideLabel
                      value={draft.osc.translation_strategy}
                      disabled={false}
                      options={[
                        {
                          value: "preferred_only",
                          label: t("settings.osc.translationStrategies.preferredOnly"),
                        },
                        {
                          value: "round_robin",
                          label: t("settings.osc.translationStrategies.roundRobin"),
                        },
                        {
                          value: "all_languages",
                          label: t("settings.osc.translationStrategies.allLanguages"),
                        },
                      ]}
                      onChange={(translation_strategy) =>
                        updateOsc({
                          translation_strategy:
                            translation_strategy as Settings["osc"]["translation_strategy"],
                        })
                      }
                    />
                  </div>
                )}
                <div className="osc-strategy-setting" data-osc-send-format="true">
                  <strong>{t("settings.osc.messageFormat")}</strong>
                  <Select
                    label={t("settings.osc.messageFormat")}
                    hideLabel
                    value={oscUnifiedFormat}
                    disabled={false}
                    options={[
                      {
                        value: "original_only",
                        label: t("modOsc.hub.sendFormatOriginalOnly"),
                      },
                      {
                        value: "translation_only",
                        label: t("modOsc.hub.sendFormatTranslationOnly"),
                      },
                      {
                        value: "original_newline_translation",
                        label: t("chatbox.formats.originalFirst"),
                      },
                      {
                        value: "translation_newline_original",
                        label: t("chatbox.formats.translationFirst"),
                      },
                      { value: "slash_separated", label: t("chatbox.formats.slash") },
                      { value: "custom", label: t("chatbox.formats.custom") },
                    ]}
                    onChange={(next) =>
                      handleOscUnifiedFormatChange(next as OscUnifiedSendFormat)
                    }
                  />
                </div>
                {oscUnifiedFormat === "custom" && (
                  <label className="osc-custom-format-setting">
                    <span>{t("settings.osc.customFormat")}</span>
                    <input
                      type="text"
                      maxLength={200}
                      placeholder="{original} / {translation}"
                      value={customFormatText}
                      aria-invalid={Boolean(customFormatError)}
                      aria-describedby={customFormatError ? "hub-custom-format-help" : undefined}
                      onChange={(event) => {
                        const next = event.target.value;
                        setCustomFormatText(next);
                        setCustomFormatError(
                          isValidChatboxCustomFormat(next)
                            ? ""
                            : t("chatbox.invalidCustomFormat"),
                        );
                      }}
                      onBlur={commitCustomFormat}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          event.currentTarget.blur();
                        }
                      }}
                    />
                    {customFormatError && (
                      <small id="hub-custom-format-help" className="error">
                        {customFormatError}
                      </small>
                    )}
                  </label>
                )}
              </div>
            </div>
          </SettingsDisclosure>
        </div>

        {/* Sink 2: UniText */}
        <div className={`mod-hub-sink-block ${unitextState}`} data-output-sink="unitext">
          <div className="mod-hub-sink-row">
            <div className="mod-hub-sink-title-line">
              <Monitor size={18} className="mod-hub-sink-icon" aria-hidden="true" />
              <h3>UniText</h3>
              <a
                className="connections-title-link-button"
                href={UNITEXT_REPOSITORY_URL}
                target="_blank"
                rel="noopener noreferrer"
                aria-label={t("settings.unitext.openRepository")}
                data-tooltip={t("settings.unitext.openRepository")}
                onClick={openUnitextRepository}
              >
                <ExternalLink size={13} aria-hidden="true" />
              </a>
              {unitextEnabled && (
                <span className={`mod-hub-sink-status ${unitextState}`}>
                  <span className="osc-connection-dot" aria-hidden="true" />
                  <span>{unitextActiveStatus}</span>
                </span>
              )}
            </div>
            <div className="mod-hub-sink-actions">
              {unitextEnabled && (
                <>
                  <button
                    className="secondary-button mod-hub-compact-btn"
                    type="button"
                    disabled={unitextBusyAction !== null || saveState === "saving"}
                    onClick={() => void handleTestUnitext()}
                  >
                    <Send size={13} />
                    {unitextBusyAction === "test"
                      ? t("settings.unitext.testing")
                      : t("modOsc.hub.testShort")}
                  </button>
                  <button
                    className="secondary-button mod-hub-compact-btn"
                    type="button"
                    disabled={unitextBusyAction !== null || saveState === "saving"}
                    onClick={() => void handleClearUnitext()}
                  >
                    <Trash2 size={13} />
                    {t("settings.unitext.clear")}
                  </button>
                  <button
                    type="button"
                    className={`secondary-button mod-hub-compact-btn mod-hub-adv-btn${unitextAdvancedOpen ? " active" : ""}`}
                    data-sink-advanced-trigger="unitext"
                    aria-expanded={unitextAdvancedOpen}
                    aria-controls={unitextAdvancedId}
                    onClick={() => setUnitextAdvancedOpen((open) => !open)}
                  >
                    <SlidersHorizontal size={13} aria-hidden="true" />
                    <span>{t("modOsc.hub.advancedShort")}</span>
                    <ChevronDown
                      size={13}
                      className={`mod-collapsible-chevron${unitextAdvancedOpen ? " expanded" : ""}`}
                      aria-hidden="true"
                    />
                  </button>
                </>
              )}
              <PreferenceToggle
                title={t("settings.unitext.enable")}
                hideLabel
                checked={unitextEnabled}
                disabled={false}
                onChange={handleToggleUnitext}
              />
            </div>
          </div>

          {!unitextEnabled && unitextPortError && (
            <small className="error mod-hub-inline-error">{unitextPortError}</small>
          )}

          <SettingsDisclosure open={unitextEnabled && (unitextAdvancedOpen || Boolean(unitextPortError))}>
            <div
              id={unitextAdvancedId}
              className="mod-hub-sink-advanced"
              data-sink-advanced="unitext"
              data-expanded={unitextAdvancedOpen || Boolean(unitextPortError) ? "true" : "false"}
            >
              <div className="mod-hub-status-block">
                <div className={`osc-connection mod-hub-status-bar ${unitextState}`} aria-live="polite">
                  <span className="osc-connection-dot" aria-hidden="true" />
                  <div>
                    <strong>{unitextStatusTitle}</strong>
                    {unitextStatusDetail && unitextStatusDetail !== unitextStatusTitle && (
                      <p>{unitextStatusDetail}</p>
                    )}
                  </div>
                  <InlinePortEndpoint
                    host={extractHostPrefix(unitextRuntime?.target)}
                    portId="unitext"
                    label={t("settings.unitext.port")}
                    value={unitextPortText}
                    error={unitextPortError}
                    errorId="hub-unitext-port-help"
                    onChange={(next) => {
                      setUnitextPortText(next);
                      setUnitextPortError("");
                    }}
                    onCommit={commitUnitextPort}
                  />
                </div>
                {unitextPortError && (
                  <small id="hub-unitext-port-help" className="error mod-hub-port-error">
                    {unitextPortError}
                  </small>
                )}
              </div>

              <div className="settings-toggle-list settings-feature-toggle mod-osc-toggles">
                <div className="osc-strategy-setting">
                  <strong>{t("settings.unitext.tier")}</strong>
                  <Select
                    label={t("settings.unitext.tier")}
                    hideLabel
                    value={draft.unitext.tier}
                    disabled={false}
                    options={[
                      { value: "auto", label: t("settings.unitext.tiers.auto") },
                      { value: "lite", label: t("settings.unitext.tiers.lite") },
                      { value: "compact", label: t("settings.unitext.tiers.compact") },
                      { value: "balanced", label: t("settings.unitext.tiers.balanced") },
                      { value: "standard", label: t("settings.unitext.tiers.standard") },
                      { value: "turbo", label: t("settings.unitext.tiers.turbo") },
                    ]}
                    onChange={(tier) => updateUniText({ tier: tier as UniTextTier })}
                  />
                </div>
                <PreferenceToggle
                  title={t("modOsc.hub.hybridStreamingTitle")}
                  description={t("modOsc.hub.hybridStreamingDesc")}
                  checked={relay.unitext.hybrid_streaming}
                  disabled={false}
                  onChange={(hybrid_streaming) =>
                    persistRelay((current) => ({
                      ...current,
                      unitext: { ...current.unitext, hybrid_streaming },
                    }))
                  }
                />
                <PreferenceToggle
                  title={t("settings.unitext.preserveOriginal")}
                  description={t("settings.unitext.preserveOriginalDescription")}
                  checked={draft.unitext.preserve_original_text}
                  disabled={false}
                  onChange={(preserve_original_text) =>
                    updateUniText({ preserve_original_text })
                  }
                />
                {playerAudioEnabled && (
                  <PreferenceToggle
                    title={t("settings.unitext.showPlayerId")}
                    description={t("settings.unitext.showPlayerIdDescription")}
                    checked={draft.unitext.show_player_id ?? true}
                    disabled={false}
                    onChange={(show_player_id) => updateUniText({ show_player_id })}
                  />
                )}
              </div>

              <div className="osc-endpoint-row mod-hub-port-grid">
                <label className="osc-endpoint-field osc-port-field">
                  <span>{t("settings.unitext.intervalMs")}</span>
                  <input
                    type="text"
                    inputMode="numeric"
                    value={intervalText}
                    aria-invalid={Boolean(intervalError)}
                    aria-describedby={intervalError ? "hub-unitext-interval-help" : undefined}
                    onChange={(event) =>
                      setIntervalText(event.target.value.replace(/\D/g, "").slice(0, 3))
                    }
                    onBlur={commitInterval}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        event.currentTarget.blur();
                      }
                    }}
                  />
                  {intervalError && (
                    <small id="hub-unitext-interval-help" className="error">
                      {intervalError}
                    </small>
                  )}
                </label>
                <label className="osc-endpoint-field osc-port-field">
                  <span>{t("settings.unitext.clearAfterSeconds")}</span>
                  <input
                    type="text"
                    inputMode="numeric"
                    value={clearAfterText}
                    aria-invalid={Boolean(clearAfterError)}
                    aria-describedby={clearAfterError ? "hub-unitext-clear-help" : undefined}
                    onChange={(event) =>
                      setClearAfterText(event.target.value.replace(/\D/g, "").slice(0, 3))
                    }
                    onBlur={commitClearAfter}
                    onKeyDown={(event) => {
                      if (event.key === "Enter") {
                        event.preventDefault();
                        event.currentTarget.blur();
                      }
                    }}
                  />
                  {clearAfterError && (
                    <small id="hub-unitext-clear-help" className="error">
                      {clearAfterError}
                    </small>
                  )}
                </label>
              </div>
            </div>
          </SettingsDisclosure>
        </div>

        {!anySinkEnabled && inbound.enabled && (
          <div className="mod-hub-context-drawer" data-context-drawer="osc-inbound">
            <div className="mod-hub-drawer-head">
              <strong>
                <Route size={14} aria-hidden="true" />
                {t("settings.oscInbound.title")}
              </strong>
              <button
                type="button"
                className="secondary-button mod-hub-compact-btn"
                onClick={() => handleToggleInbound(false)}
              >
                {t("modOsc.hub.disableInbound")}
              </button>
            </div>
            <OscInboundLiveStatus
              inbound={inbound}
              fallbackRuntime={health?.osc_inbound}
              oscEnabled={oscEnabled}
              unitextEnabled={unitextEnabled}
              oscPort={draft.osc.port}
              portText={inboundPortText}
              portError={inboundPortError}
              onPortChange={(next) => {
                setInboundPortText(next);
                setInboundPortError("");
              }}
              onPortCommit={commitInboundPort}
            />
          </div>
        )}
      </div>

      {/* Scheme A: Recessed shared tray with dynamic scope header (auto-expands when either sink is ON) */}
      <SettingsDisclosure open={anySinkEnabled}>
        <div className="mod-hub-shared-tray" data-shared-output-tray="true">
          <div
            className="mod-hub-shared-scope"
            data-shared-scope={bothSinks ? "both" : oscEnabled ? "osc" : "unitext"}
          >
            <Layers size={13} aria-hidden="true" />
            <span>{t(sharedScopeKey)}</span>
          </div>

          <div className="mod-hub-sources-panel">
            <div className="mod-hub-sources-head">
              <div className="mod-hub-sources-title">
                <strong>{t("modOsc.hub.sourcesHeading")}</strong>
                <small>
                  {t(oscEnabled ? "modOsc.hub.sourcesHint" : "modOsc.hub.sourcesHintUnitextOnly")}
                </small>
              </div>
              {oscEnabled && scheduleModified && (
                <button
                  type="button"
                  className="secondary-button mod-osc-reset-btn"
                  data-reset-priority="true"
                  onClick={resetScheduleDefaults}
                >
                  <RotateCcw size={13} />
                  {t("modOsc.resetPriority")}
                </button>
              )}
            </div>

            {/* 5-Source Routing List (draggable + inline hold seconds when OSC Chatbox is enabled) */}
            <div
              ref={matrixRef}
              className={`mod-hub-source-matrix${sourceDrag ? " is-drag-active" : ""}`}
              role="list"
              aria-label={t("modOsc.hub.sourcesHeading")}
            >
              {relay.priority_order.map((channel, index) => {
                const { oscActive, onToggleOsc, unitextActive, onToggleUnitext } =
                  getSourceControls(channel);
                const label = t(`modOsc.channels.${channel}.label`);
                const isPlaceholder = sourceDrag?.channel === channel;
                const shiftY = sourceDrag
                  ? computeDragSlotShift(index, sourceDrag.fromIndex, sourceDrag.toIndex, sourceDrag.shiftPx)
                  : 0;
                return (
                  <div
                    key={channel}
                    data-source-slot={channel}
                    className={`mod-hub-source-slot${isPlaceholder ? " is-placeholder" : ""}`}
                    style={shiftY ? { transform: `translate3d(0, ${shiftY}px, 0)` } : undefined}
                  >
                    <div
                      className={`mod-hub-source-row${oscEnabled ? " is-draggable" : ""}`}
                      role="listitem"
                      data-output-source={channel}
                      onPointerDown={oscEnabled ? (event) => startSourceDrag(channel, event) : undefined}
                      onDragStart={(event) => event.preventDefault()}
                    >
                      {oscEnabled && (
                        <button
                          type="button"
                          className="mod-hub-drag-handle"
                          data-source-drag-handle={channel}
                          aria-label={t("modOsc.hub.dragReorderLabel", { channel: label })}
                          data-tooltip={t("modOsc.hub.dragReorderHint")}
                          onKeyDown={(event) => {
                            if (event.key === "ArrowUp") {
                              event.preventDefault();
                              moveChannel(channel, -1);
                            } else if (event.key === "ArrowDown") {
                              event.preventDefault();
                              moveChannel(channel, 1);
                            }
                          }}
                        >
                          <GripVertical size={14} aria-hidden="true" />
                        </button>
                      )}
                      <span className="mod-hub-source-icon" aria-hidden="true">
                        {renderSourceIcon(channel)}
                      </span>
                      <div className="mod-hub-source-copy">
                        <strong>{label}</strong>
                        <small>
                          {channel === "osc_inbound"
                            ? `127.0.0.1:${inbound.port} · ${t("modOsc.channels.osc_inbound.hint")}`
                            : t(`modOsc.channels.${channel}.hint`)}
                        </small>
                      </div>
                      <div className="mod-hub-source-right">
                        {oscActive && (
                          <label
                            className="mod-osc-hold-input mod-hub-row-hold"
                            data-source-hold={channel}
                            data-tooltip={t("modOsc.hub.holdTooltip")}
                          >
                            <span>{t("modOsc.holdLabel")}</span>
                            <input
                              type="text"
                              inputMode="numeric"
                              aria-label={`${label} ${t("modOsc.holdLabel")}`}
                              value={holdDrafts[channel]}
                              onChange={(event) => {
                                const digits = event.target.value.replace(/\D/g, "").slice(0, 2);
                                setHoldDrafts((prev) => ({ ...prev, [channel]: digits }));
                              }}
                              onBlur={() => commitHoldSeconds(channel)}
                              onKeyDown={(event) => {
                                if (event.key === "Enter") {
                                  event.preventDefault();
                                  event.currentTarget.blur();
                                }
                              }}
                            />
                            <span className="mod-osc-hold-unit">{t("modOsc.secondsUnit")}</span>
                          </label>
                        )}
                        <div className="mod-hub-source-pills">
                          {oscEnabled && (
                            <button
                              type="button"
                              className={`mod-hub-sink-pill ${oscActive ? "active" : ""}`}
                              data-source-sink="osc"
                              aria-pressed={oscActive}
                              onClick={onToggleOsc}
                            >
                              {bothSinks
                                ? t("modOsc.hub.pillChatbox")
                                : t(oscActive ? "modOsc.hub.pillOn" : "modOsc.hub.pillOff")}
                            </button>
                          )}
                          {unitextEnabled && (
                            <button
                              type="button"
                              className={`mod-hub-sink-pill ${unitextActive ? "active" : ""}`}
                              data-source-sink="unitext"
                              aria-pressed={unitextActive}
                              onClick={onToggleUnitext}
                            >
                              {bothSinks
                                ? t("modOsc.hub.pillUnitext")
                                : t(unitextActive ? "modOsc.hub.pillOn" : "modOsc.hub.pillOff")}
                            </button>
                          )}
                        </div>
                      </div>
                    </div>
                  </div>
                );
              })}
            </div>

            {sourceDrag && typeof document !== "undefined" && document.body instanceof HTMLElement
              ? createPortal(
                  (() => {
                    const { oscActive, unitextActive } = getSourceControls(sourceDrag.channel);
                    return (
                      <div
                        className="mod-hub-drag-ghost"
                        style={{
                          transform: `translate3d(${sourceDrag.x}px, ${sourceDrag.y}px, 0) scale(1.015)`,
                          width: `${sourceDrag.width}px`,
                        }}
                        aria-hidden="true"
                      >
                        <GripVertical size={14} className="mod-hub-drag-ghost-grip" />
                        <span className="mod-hub-source-icon">
                          {renderSourceIcon(sourceDrag.channel)}
                        </span>
                        <div className="mod-hub-source-copy">
                          <strong>{t(`modOsc.channels.${sourceDrag.channel}.label`)}</strong>
                          <small>{t(`modOsc.channels.${sourceDrag.channel}.hint`)}</small>
                        </div>
                        <div className="mod-hub-source-right">
                          {oscActive && (
                            <span className="mod-hub-ghost-hold">
                              {t("modOsc.holdLabel")} {holdDrafts[sourceDrag.channel]} {t("modOsc.secondsUnit")}
                            </span>
                          )}
                          <div className="mod-hub-source-pills">
                            {oscEnabled && (
                              <span className={`mod-hub-sink-pill ${oscActive ? "active" : ""}`}>
                                {bothSinks
                                  ? t("modOsc.hub.pillChatbox")
                                  : t(oscActive ? "modOsc.hub.pillOn" : "modOsc.hub.pillOff")}
                              </span>
                            )}
                            {unitextEnabled && (
                              <span className={`mod-hub-sink-pill ${unitextActive ? "active" : ""}`}>
                                {bothSinks
                                  ? t("modOsc.hub.pillUnitext")
                                  : t(unitextActive ? "modOsc.hub.pillOn" : "modOsc.hub.pillOff")}
                              </span>
                            )}
                          </div>
                        </div>
                      </div>
                    );
                  })(),
                  document.body,
                )
              : null}

            {/* Contextual Drawer A: World / Player filters (ONLY when world or player is active) */}
            {(anyWorldActive || anyPlayerActive) && (
              <div className="mod-hub-context-drawer" data-context-drawer="world-player">
                {anyWorldActive && (
                  <div className="mod-hub-subchips-row">
                    <span className="mod-osc-row-label">{t("modOsc.hub.worldSubSources")}</span>
                    <div className="mod-hub-chip-grid">
                      <button
                        type="button"
                        className={`speaker-chip ${worldAudioSubActive ? "active" : ""}`}
                        aria-pressed={worldAudioSubActive}
                        onClick={() => handleToggleWorldSub("world_audio")}
                      >
                        <Volume2 size={12} />
                        {t("modOsc.hub.subWorldAudio")}
                      </button>
                      <button
                        type="button"
                        className={`speaker-chip ${gameOcrSubActive ? "active" : ""}`}
                        aria-pressed={gameOcrSubActive}
                        onClick={() => handleToggleWorldSub("game_ocr")}
                      >
                        <ScanText size={12} />
                        {t("modOsc.hub.subGameOcr")}
                      </button>
                    </div>
                  </div>
                )}

                <div className="settings-toggle-list settings-feature-toggle mod-osc-toggles">
                  {showRelayTranslationOnlyToggle && (
                    <div data-world-relay-translation-only="true">
                      <PreferenceToggle
                        title={t("modOsc.translationOnlyTitle")}
                        description={t("modOsc.translationOnlyDesc")}
                        checked={relay.translation_only}
                        disabled={false}
                        onChange={(translation_only) =>
                          persistRelay((current) => ({ ...current, translation_only }))
                        }
                      />
                    </div>
                  )}
                  <PreferenceToggle
                    title={t("modOsc.skipUntranslatedTitle")}
                    description={t("modOsc.skipUntranslatedDesc")}
                    checked={sharedSkipUntranslated}
                    disabled={false}
                    onChange={(checked) =>
                      persistRelay((current) => ({
                        ...current,
                        skip_untranslated_relay: checked,
                        unitext: { ...current.unitext, skip_untranslated: checked },
                      }))
                    }
                  />
                  <PreferenceToggle
                    title={t("modOsc.voiceprintFilterTitle")}
                    description={t("modOsc.voiceprintFilterDesc")}
                    checked={sharedVoiceprintFilter}
                    disabled={false}
                    onChange={(checked) =>
                      persistRelay((current) => ({
                        ...current,
                        filter_vrc_players_by_voiceprint: checked,
                        unitext: { ...current.unitext, filter_vrc_players_by_voiceprint: checked },
                      }))
                    }
                  />
                </div>

                {profiles.length > 0 && (
                  <div className="mod-osc-whitelist">
                    <div className="mod-hub-whitelist-head">
                      <span>{t("modOsc.hub.whitelistTitle")}</span>
                      {relay.allowed_profile_ids.length > 0 && (
                        <button
                          type="button"
                          className="live-audio-link-btn"
                          onClick={() =>
                            persistRelay((current) => ({ ...current, allowed_profile_ids: [] }))
                          }
                        >
                          {t("modOsc.hub.whitelistClear")}
                        </button>
                      )}
                    </div>
                    <div className="mod-hub-chip-grid">
                      {profiles.slice(0, 12).map((profile) => {
                        const selected = relay.allowed_profile_ids.includes(profile.id);
                        return (
                          <button
                            key={profile.id}
                            type="button"
                            className={`speaker-chip ${selected ? "active" : ""}`}
                            onClick={() => toggleAllowedProfile(profile.id)}
                          >
                            <span
                              className="speaker-dot-mini"
                              style={{ background: profile.color }}
                              aria-hidden="true"
                            />
                            {profile.display_name}
                          </button>
                        );
                      })}
                    </div>
                  </div>
                )}

                {anyWorldActive && (
                  <div className="mod-hub-prefix-row">
                    <span>{t("modOsc.hub.prefixLabel")}</span>
                    <input
                      type="text"
                      maxLength={20}
                      value={prefixDraft}
                      placeholder="[世界]"
                      onChange={(event) => setPrefixDraft(event.target.value)}
                      onBlur={() => {
                        if (prefixDraft !== relay.world_prefix) {
                          persistRelay((current) => ({ ...current, world_prefix: prefixDraft }));
                        }
                      }}
                      onKeyDown={(event) => {
                        if (event.key === "Enter") {
                          event.preventDefault();
                          persistRelay((current) => ({ ...current, world_prefix: prefixDraft }));
                        }
                      }}
                    />
                    <button
                      type="button"
                      className="secondary-button"
                      disabled={prefixDraft === relay.world_prefix}
                      onClick={() =>
                        persistRelay((current) => ({ ...current, world_prefix: prefixDraft }))
                      }
                    >
                      <Check size={13} />
                    </button>
                  </div>
                )}
              </div>
            )}

            {/* Contextual Drawer B: Third-party OSC Inbound inline config */}
            {(inbound.enabled || Boolean(inboundPortError)) && (
              <div className="mod-hub-context-drawer" data-context-drawer="osc-inbound">
                <div className="mod-hub-drawer-head">
                  <strong>
                    <Route size={14} aria-hidden="true" />
                    {t("settings.oscInbound.title")}
                  </strong>
                  {inbound.enabled && (
                    <button
                      type="button"
                      className="secondary-button mod-hub-compact-btn"
                      onClick={() => handleToggleInbound(false)}
                    >
                      {t("modOsc.hub.disableInbound")}
                    </button>
                  )}
                </div>

                <OscInboundLiveStatus
                  inbound={inbound}
                  fallbackRuntime={health?.osc_inbound}
                  oscEnabled={oscEnabled}
                  unitextEnabled={unitextEnabled}
                  oscPort={draft.osc.port}
                  portText={inboundPortText}
                  portError={inboundPortError}
                  onPortChange={(next) => {
                    setInboundPortText(next);
                    setInboundPortError("");
                  }}
                  onPortCommit={commitInboundPort}
                />

                <div className="settings-toggle-list settings-feature-toggle mod-osc-toggles">
                  <PreferenceToggle
                    title={t("settings.oscInbound.interceptChatbox")}
                    checked={inbound.intercept_chatbox_input}
                    disabled={false}
                    onChange={(intercept_chatbox_input) =>
                      updateOscInbound({ intercept_chatbox_input })
                    }
                  />
                  <PreferenceToggle
                    title={t("settings.oscInbound.forwardUnmatched")}
                    checked={inbound.forward_unmatched}
                    disabled={false}
                    onChange={(forward_unmatched) => updateOscInbound({ forward_unmatched })}
                  />
                </div>
              </div>
            )}

            {relayFeedback && <small className="error">{relayFeedback}</small>}
          </div>

          <div className="mod-hub-shared-mute">
            <PreferenceToggle
              title={t("modOsc.hub.muteSyncTitle")}
              description={t("modOsc.muteSyncDesc")}
              checked={sharedMuteSyncChecked}
              disabled={false}
              onChange={handleSharedMuteSync}
            />
          </div>
        </div>
      </SettingsDisclosure>
    </section>
  );
}
