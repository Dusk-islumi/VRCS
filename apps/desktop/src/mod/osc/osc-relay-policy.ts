export type OscSourceChannel =
  | "manual"
  | "osc_inbound"
  | "microphone"
  | "world"
  | "player";

export type OscSourceHoldSeconds = Record<OscSourceChannel, number>;

export const MAX_OSC_HOLD_SECONDS = 30;

export const DEFAULT_OSC_PRIORITY_ORDER: readonly OscSourceChannel[] = [
  "manual",
  "osc_inbound",
  "microphone",
  "world",
  "player",
];

export const DEFAULT_OSC_HOLD_SECONDS: OscSourceHoldSeconds = {
  manual: 5,
  osc_inbound: 4,
  microphone: 4,
  world: 3,
  player: 3,
};

export interface UnitextRoutingSettings {
  include_manual: boolean;
  include_osc_inbound: boolean;
  include_microphone: boolean;
  include_world_audio: boolean;
  include_game_ocr: boolean;
  include_player_voices: boolean;
  skip_untranslated: boolean;
  filter_vrc_players_by_voiceprint: boolean;
  hybrid_streaming: boolean;
}

export const DEFAULT_UNITEXT_ROUTING: UnitextRoutingSettings = {
  include_manual: true,
  include_osc_inbound: true,
  include_microphone: true,
  include_world_audio: true,
  include_game_ocr: true,
  include_player_voices: true,
  skip_untranslated: false,
  filter_vrc_players_by_voiceprint: false,
  hybrid_streaming: true,
};

export interface OscRelaySettings {
  enabled: boolean;
  include_manual: boolean;
  include_osc_inbound: boolean;
  include_microphone: boolean;
  include_game_ocr: boolean;
  include_world_audio: boolean;
  include_player_voices: boolean;
  filter_vrc_players_by_voiceprint: boolean;
  dual_world_audio_enabled: boolean;
  translation_only: boolean;
  osc_original_only: boolean;
  skip_untranslated_relay: boolean;
  allow_when_muted: boolean;
  world_prefix: string;
  allowed_profile_ids: string[];
  priority_order: OscSourceChannel[];
  hold_seconds: OscSourceHoldSeconds;
  unitext: UnitextRoutingSettings;
}

export type OscUnifiedSendFormat =
  | "original_only"
  | "translation_only"
  | "original_newline_translation"
  | "translation_newline_original"
  | "slash_separated"
  | "custom";

export type VrchatPortTarget = "osc" | "unitext" | "inbound";
export type VrchatPortError = "invalid_port" | "conflict_osc" | "conflict_unitext";

export interface VrchatPortContext {
  oscPort: number;
  unitextEnabled: boolean;
  unitextPort: number;
  inboundEnabled: boolean;
  inboundPort: number;
}

export function normalizeOscPriorityOrder(
  order?: readonly OscSourceChannel[] | null,
): OscSourceChannel[] {
  const seen = new Set<OscSourceChannel>();
  const result: OscSourceChannel[] = [];
  for (const ch of order ?? []) {
    if ((DEFAULT_OSC_PRIORITY_ORDER as readonly string[]).includes(ch) && !seen.has(ch)) {
      seen.add(ch);
      result.push(ch);
    }
  }
  for (const ch of DEFAULT_OSC_PRIORITY_ORDER) {
    if (!seen.has(ch)) {
      seen.add(ch);
      result.push(ch);
    }
  }
  return result;
}

export function normalizeOscHoldSeconds(
  hold?: Partial<OscSourceHoldSeconds> | null,
): OscSourceHoldSeconds {
  const clamp = (value: unknown, fallback: number) => {
    const parsed = typeof value === "number" ? value : Number(value);
    if (!Number.isFinite(parsed)) return fallback;
    return Math.max(0, Math.min(MAX_OSC_HOLD_SECONDS, Math.round(parsed)));
  };
  return {
    manual: clamp(hold?.manual, DEFAULT_OSC_HOLD_SECONDS.manual),
    osc_inbound: clamp(hold?.osc_inbound, DEFAULT_OSC_HOLD_SECONDS.osc_inbound),
    microphone: clamp(hold?.microphone, DEFAULT_OSC_HOLD_SECONDS.microphone),
    world: clamp(hold?.world, DEFAULT_OSC_HOLD_SECONDS.world),
    player: clamp(hold?.player, DEFAULT_OSC_HOLD_SECONDS.player),
  };
}

export function normalizeUnitextRoutingSettings(
  raw?: Partial<UnitextRoutingSettings> | null,
): UnitextRoutingSettings {
  return {
    include_manual: raw?.include_manual ?? DEFAULT_UNITEXT_ROUTING.include_manual,
    include_osc_inbound: raw?.include_osc_inbound ?? DEFAULT_UNITEXT_ROUTING.include_osc_inbound,
    include_microphone: raw?.include_microphone ?? DEFAULT_UNITEXT_ROUTING.include_microphone,
    include_world_audio: raw?.include_world_audio ?? DEFAULT_UNITEXT_ROUTING.include_world_audio,
    include_game_ocr: raw?.include_game_ocr ?? DEFAULT_UNITEXT_ROUTING.include_game_ocr,
    include_player_voices:
      raw?.include_player_voices ?? DEFAULT_UNITEXT_ROUTING.include_player_voices,
    skip_untranslated: raw?.skip_untranslated ?? DEFAULT_UNITEXT_ROUTING.skip_untranslated,
    filter_vrc_players_by_voiceprint:
      raw?.filter_vrc_players_by_voiceprint
      ?? DEFAULT_UNITEXT_ROUTING.filter_vrc_players_by_voiceprint,
    hybrid_streaming: raw?.hybrid_streaming ?? DEFAULT_UNITEXT_ROUTING.hybrid_streaming,
  };
}

export function normalizeOscRelaySettings(
  raw?: Partial<OscRelaySettings> | null,
): OscRelaySettings {
  return {
    enabled: Boolean(raw?.enabled),
    include_manual: raw?.include_manual ?? true,
    include_osc_inbound: raw?.include_osc_inbound ?? true,
    include_microphone: raw?.include_microphone ?? true,
    include_game_ocr: raw?.include_game_ocr ?? true,
    include_world_audio: raw?.include_world_audio ?? true,
    include_player_voices: raw?.include_player_voices ?? false,
    filter_vrc_players_by_voiceprint: raw?.filter_vrc_players_by_voiceprint ?? true,
    dual_world_audio_enabled: raw?.dual_world_audio_enabled ?? true,
    translation_only: raw?.translation_only ?? true,
    osc_original_only: raw?.osc_original_only ?? false,
    skip_untranslated_relay: raw?.skip_untranslated_relay ?? true,
    allow_when_muted: true,
    world_prefix: raw?.world_prefix ?? "[世界]",
    allowed_profile_ids: Array.isArray(raw?.allowed_profile_ids) ? raw.allowed_profile_ids : [],
    priority_order: normalizeOscPriorityOrder(raw?.priority_order),
    hold_seconds: normalizeOscHoldSeconds(raw?.hold_seconds),
    unitext: normalizeUnitextRoutingSettings(raw?.unitext),
  };
}

export function deriveUnitextCoarseGates(unitext: UnitextRoutingSettings): {
  include_microphone: boolean;
  include_speaker: boolean;
} {
  return {
    include_microphone: unitext.include_microphone,
    include_speaker:
      unitext.include_world_audio
      || unitext.include_game_ocr
      || unitext.include_player_voices,
  };
}

export function moveOscPriorityChannel(
  order: readonly OscSourceChannel[],
  channel: OscSourceChannel,
  delta: -1 | 1,
): OscSourceChannel[] {
  const normalized = normalizeOscPriorityOrder(order);
  const index = normalized.indexOf(channel);
  if (index < 0) return normalized;
  const target = index + delta;
  if (target < 0 || target >= normalized.length) return normalized;
  const next = [...normalized];
  [next[index], next[target]] = [next[target], next[index]];
  return next;
}

export function moveOscPriorityToIndex(
  order: readonly OscSourceChannel[],
  fromChannel: OscSourceChannel,
  toIndex: number,
): OscSourceChannel[] {
  const normalized = normalizeOscPriorityOrder(order);
  const fromIndex = normalized.indexOf(fromChannel);
  if (fromIndex < 0) return normalized;
  const clampedTo = Math.max(0, Math.min(normalized.length - 1, Math.round(toIndex)));
  if (clampedTo === fromIndex) return normalized;
  const next = [...normalized];
  next.splice(fromIndex, 1);
  next.splice(clampedTo, 0, fromChannel);
  return next;
}

export function computeDragSlotShift(
  index: number,
  fromIndex: number,
  toIndex: number,
  shiftPx: number,
): number {
  if (fromIndex === toIndex || shiftPx === 0) return 0;
  if (index === fromIndex) return (toIndex - fromIndex) * shiftPx;
  if (fromIndex < toIndex && index > fromIndex && index <= toIndex) return -shiftPx;
  if (fromIndex > toIndex && index >= toIndex && index < fromIndex) return shiftPx;
  return 0;
}

export function resolveOscUnifiedSendFormat(
  osc: {
    preserve_original_text: boolean;
    message_format?: "original_newline_translation" | "translation_newline_original" | "slash_separated" | "custom";
  },
  relay: { osc_original_only: boolean },
): OscUnifiedSendFormat {
  if (relay.osc_original_only) return "original_only";
  if (!osc.preserve_original_text) return "translation_only";
  return osc.message_format ?? "original_newline_translation";
}

export function applyOscUnifiedSendFormat(format: OscUnifiedSendFormat): {
  oscPatch: {
    preserve_original_text: boolean;
    message_format?: "original_newline_translation" | "translation_newline_original" | "slash_separated" | "custom";
  };
  oscOriginalOnly: boolean;
} {
  if (format === "original_only") {
    return {
      oscPatch: { preserve_original_text: true },
      oscOriginalOnly: true,
    };
  }
  if (format === "translation_only") {
    return {
      oscPatch: { preserve_original_text: false },
      oscOriginalOnly: false,
    };
  }
  return {
    oscPatch: { preserve_original_text: true, message_format: format },
    oscOriginalOnly: false,
  };
}

export function toggleChatboxRelaySource(
  settings: OscRelaySettings,
  source: OscSourceChannel,
): OscRelaySettings {
  if (source === "manual") {
    return { ...settings, include_manual: !settings.include_manual };
  }
  if (source === "osc_inbound") {
    return { ...settings, include_osc_inbound: !settings.include_osc_inbound };
  }
  if (source === "microphone") {
    return { ...settings, include_microphone: !settings.include_microphone };
  }
  if (source === "world") {
    const active = settings.enabled && (settings.include_world_audio || settings.include_game_ocr);
    if (!active) {
      return {
        ...settings,
        enabled: true,
        include_world_audio: true,
        include_game_ocr: true,
        include_player_voices: settings.enabled ? settings.include_player_voices : false,
      };
    }
    const keepEnabled = settings.include_player_voices;
    return {
      ...settings,
      enabled: keepEnabled,
      include_world_audio: false,
      include_game_ocr: false,
    };
  }

  const active = settings.enabled && settings.include_player_voices;
  if (!active) {
    return {
      ...settings,
      enabled: true,
      include_world_audio: settings.enabled ? settings.include_world_audio : false,
      include_game_ocr: settings.enabled ? settings.include_game_ocr : false,
      include_player_voices: true,
    };
  }
  const keepEnabled = settings.include_world_audio || settings.include_game_ocr;
  return {
    ...settings,
    enabled: keepEnabled,
    include_player_voices: false,
  };
}

export function toggleUnitextRoutingSource(
  settings: OscRelaySettings,
  source: "manual" | "osc_inbound" | "microphone" | "world" | "player",
  coarse?: { includeMicrophone?: boolean; includeSpeaker?: boolean },
): OscRelaySettings {
  const coarseMic = coarse?.includeMicrophone ?? true;
  const coarseSpeaker = coarse?.includeSpeaker ?? true;
  const effMic = coarseMic && settings.unitext.include_microphone;
  const effWorldAudio = coarseSpeaker && settings.unitext.include_world_audio;
  const effGameOcr = coarseSpeaker && settings.unitext.include_game_ocr;
  const effPlayer = coarseSpeaker && settings.unitext.include_player_voices;

  if (source === "manual") {
    return {
      ...settings,
      unitext: { ...settings.unitext, include_manual: !settings.unitext.include_manual },
    };
  }
  if (source === "osc_inbound") {
    return {
      ...settings,
      unitext: { ...settings.unitext, include_osc_inbound: !settings.unitext.include_osc_inbound },
    };
  }
  if (source === "microphone") {
    return {
      ...settings,
      unitext: { ...settings.unitext, include_microphone: !effMic },
    };
  }
  if (source === "world") {
    const active = effWorldAudio || effGameOcr;
    return {
      ...settings,
      unitext: {
        ...settings.unitext,
        include_world_audio: !active,
        include_game_ocr: !active,
        include_player_voices: effPlayer,
      },
    };
  }
  return {
    ...settings,
    unitext: {
      ...settings.unitext,
      include_world_audio: effWorldAudio,
      include_game_ocr: effGameOcr,
      include_player_voices: !effPlayer,
    },
  };
}

export function validateVrchatPort(
  target: VrchatPortTarget,
  candidatePort: number,
  context: VrchatPortContext,
): VrchatPortError | null {
  if (!Number.isInteger(candidatePort) || candidatePort < 1 || candidatePort > 65_535) {
    return "invalid_port";
  }
  if (target === "osc") {
    if (context.inboundEnabled && candidatePort === context.inboundPort) {
      return "conflict_osc";
    }
    return null;
  }
  if (target === "unitext") {
    if (context.inboundEnabled && candidatePort === context.inboundPort) {
      return "conflict_unitext";
    }
    return null;
  }
  if (candidatePort === context.oscPort) {
    return "conflict_osc";
  }
  if (context.unitextEnabled && (candidatePort === context.unitextPort || candidatePort === 9001)) {
    return "conflict_unitext";
  }
  return null;
}

export function validateUnitextEnable(context: VrchatPortContext): VrchatPortError | null {
  if (
    context.inboundEnabled
    && (context.unitextPort === context.inboundPort || context.inboundPort === 9001)
  ) {
    return "conflict_unitext";
  }
  return null;
}

export interface LatestWriteQueue<T, R> {
  enqueue: (value: T) => Promise<R>;
  isBusy: () => boolean;
}

export function createLatestWriteQueue<T, R>(
  writer: (value: T) => Promise<R>,
): LatestWriteQueue<T, R> {
  let inFlight = false;
  let pending: {
    value: T;
    waiters: Array<{ resolve: (result: R) => void; reject: (reason: unknown) => void }>;
  } | null = null;

  const drain = () => {
    if (inFlight || !pending) return;
    const batch = pending;
    pending = null;
    inFlight = true;
    void writer(batch.value).then(
      (result) => {
        inFlight = false;
        for (const waiter of batch.waiters) waiter.resolve(result);
        drain();
      },
      (reason) => {
        inFlight = false;
        for (const waiter of batch.waiters) waiter.reject(reason);
        drain();
      },
    );
  };

  return {
    enqueue(value: T): Promise<R> {
      return new Promise<R>((resolve, reject) => {
        if (pending) {
          pending.value = value;
          pending.waiters.push({ resolve, reject });
        } else {
          pending = { value, waiters: [{ resolve, reject }] };
        }
        drain();
      });
    },
    isBusy: () => inFlight || pending !== null,
  };
}
