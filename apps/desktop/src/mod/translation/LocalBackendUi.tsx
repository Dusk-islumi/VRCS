import { Cloud, Cpu, Zap } from "lucide-react";
import { useTranslation } from "react-i18next";

import { CapabilityNotice, type Capability } from "../../core-client/capabilities";
import type { ApiCapability } from "../../providers/types";
import { Select } from "../../settings/SettingsControls";
import type { TranslationBackend } from "../../settings/types";
import { PLAMO_LOCAL_MODEL_ID } from "../../translation/translation-languages";
import {
  getLocalTranslationBackend,
  NLLB_LOCAL_MODEL_ID,
  OPUS_MT_LOCAL_MODEL_ID,
} from "./local-backends";

export function TranslationBackendIcon({ backend }: { backend: TranslationBackend }) {
  const spec = getLocalTranslationBackend(backend);
  if (!spec) return <Cloud size={14} />;
  if (spec.icon === "zap") return <Zap size={14} />;
  return <Cpu size={14} />;
}

export function LocalTranslationModelCard({
  capability,
  backend,
  model,
  disabled = false,
  localTranslationCapability,
  onSelectLocalModel,
}: {
  capability: ApiCapability;
  backend?: string | null;
  model?: string | null;
  disabled?: boolean;
  localTranslationCapability?: Capability;
  onSelectLocalModel?: (backend: "plamo_local" | "opus_mt_local", modelId: string) => void;
}) {
  const { t } = useTranslation();
  if (capability !== "text_translation") return null;
  const spec = getLocalTranslationBackend(backend);
  if (!spec) return null;

  const selectedKey = backend === "plamo_local"
    ? `plamo_local::${PLAMO_LOCAL_MODEL_ID}`
    : model === NLLB_LOCAL_MODEL_ID
      ? `opus_mt_local::${NLLB_LOCAL_MODEL_ID}`
      : `opus_mt_local::${OPUS_MT_LOCAL_MODEL_ID}`;

  const plamoSupported = localTranslationCapability?.supported ?? true;

  if (onSelectLocalModel) {
    return (
      <div className="mod-local-translation-picker">
        <Select
          label={t("settings.translation.localModel")}
          value={selectedKey}
          disabled={disabled}
          options={[
            {
              value: `plamo_local::${PLAMO_LOCAL_MODEL_ID}`,
              label: t("modTranslation.localModels.plamo"),
              disabled: !plamoSupported,
              description: !plamoSupported ? t("platform.local_translation_unavailable") : undefined,
            },
            {
              value: `opus_mt_local::${OPUS_MT_LOCAL_MODEL_ID}`,
              label: t("modTranslation.localModels.opusMt"),
            },
            {
              value: `opus_mt_local::${NLLB_LOCAL_MODEL_ID}`,
              label: t("modTranslation.localModels.nllb"),
            },
          ]}
          onChange={(nextKey) => {
            const [nextBackend, nextModel] = nextKey.split("::");
            if (nextBackend === "plamo_local" || nextBackend === "opus_mt_local") {
              onSelectLocalModel(nextBackend, nextModel);
            }
          }}
        />
        <small className="settings-field-note">
          {backend === "plamo_local"
            ? t("modTranslation.localModelHints.plamo")
            : model === NLLB_LOCAL_MODEL_ID
              ? t("modTranslation.localModelHints.nllb")
              : t("modTranslation.localModelHints.opusMt")}
        </small>
        {spec.needsLlamaRuntime && <CapabilityNotice capability={localTranslationCapability} />}
      </div>
    );
  }

  return (
    <>
      <div className="model-selection-inherited-card" role="status">
        <span>{t("settings.translation.localModel")}</span>
        <strong>
          {backend === "opus_mt_local" && model === NLLB_LOCAL_MODEL_ID
            ? "NLLB-200 Distilled 600M · CPU"
            : backend === "opus_mt_local" && model === OPUS_MT_LOCAL_MODEL_ID
              ? "OPUS-MT (en→zh) · CPU"
              : spec.cardTitle}
        </strong>
        {spec.cardNoteKey && <small>{t(spec.cardNoteKey)}</small>}
      </div>
      {spec.needsLlamaRuntime && <CapabilityNotice capability={localTranslationCapability} />}
    </>
  );
}
