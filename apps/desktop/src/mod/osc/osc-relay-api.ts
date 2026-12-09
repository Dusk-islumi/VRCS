import { request } from "../../core-client/transport";
import type { OscRuntimeStatus, UniTextRuntimeStatus } from "../../integrations/types";
import {
  createLatestWriteQueue,
  normalizeOscRelaySettings,
  type OscRelaySettings,
} from "./osc-relay-policy";

export * from "./osc-relay-policy";
export type { OscRuntimeStatus, UniTextRuntimeStatus };

export interface OscRelayStatus {
  settings: OscRelaySettings;
  osc_enabled: boolean;
  osc_status: OscRuntimeStatus;
  output_mode: string;
  world_audio_running: boolean;
  unitext_status: UniTextRuntimeStatus;
  unitext_include_speaker: boolean;
}

type OscRelayListener = (settings: OscRelaySettings) => void;

let cachedRelaySettings: OscRelaySettings = normalizeOscRelaySettings();
const relayListeners = new Set<OscRelayListener>();

function publishRelaySettings(raw?: Partial<OscRelaySettings> | null): OscRelaySettings {
  const normalized = normalizeOscRelaySettings(raw);
  cachedRelaySettings = normalized;
  for (const listener of relayListeners) {
    listener(normalized);
  }
  return normalized;
}

export function getCachedOscRelaySettings(): OscRelaySettings {
  return cachedRelaySettings;
}

export function subscribeOscRelaySettings(listener: OscRelayListener): () => void {
  relayListeners.add(listener);
  return () => {
    relayListeners.delete(listener);
  };
}

const rawUpdateOscRelay = (settings: OscRelaySettings) =>
  request<OscRelayStatus>("/api/osc/relay", {
    method: "PUT",
    body: JSON.stringify(settings),
  }).then((res) => {
    publishRelaySettings(res.settings);
    return res;
  });

const relayWriteQueue = createLatestWriteQueue<OscRelaySettings, OscRelayStatus>(rawUpdateOscRelay);

export const oscRelayApi = {
  get: () =>
    request<OscRelayStatus>("/api/osc/relay").then((res) => {
      publishRelaySettings(res.settings);
      return res;
    }),
  update: (settings: OscRelaySettings) => {
    publishRelaySettings(settings);
    return relayWriteQueue.enqueue(settings);
  },
};
