import { Cloud, Cpu, Languages, Zap } from "lucide-react";
import { useTranslation } from "react-i18next";

import { CapabilityNotice, type Capability } from "../../core-client/capabilities";
import type { ApiCapability } from "../../providers/types";
import type { TranslationBackend } from "../../settings/types";
import { getLocalTranslationBackend } from "./local-backends";

export function TranslationBackendIcon({ backend }: { backend: TranslationBackend }) {
  const spec = getLocalTranslationBackend(backend);
  if (!spec) return <Cloud size={14} />;
  if (spec.icon === "zap") return <Zap size={14} />;
  if (spec.icon === "languages") return <Languages size={14} />;
  return <Cpu size={14} />;
}

export function LocalTranslationModelCard({
  capability,
  backend,
  localTranslationCapability,
}: {
  capability: ApiCapability;
  backend?: string | null;
  localTranslationCapability?: Capability;
}) {
  const { t } = useTranslation();
  if (capability !== "text_translation") return null;
  const spec = getLocalTranslationBackend(backend);
  if (!spec) return null;
  return (
    <>
      <div className="model-selection-inherited-card" role="status">
        <span>{t("settings.translation.localModel")}</span>
        <strong>{spec.cardTitle}</strong>
        {spec.cardNoteKey && <small>{t(spec.cardNoteKey)}</small>}
      </div>
      {spec.needsLlamaRuntime && <CapabilityNotice capability={localTranslationCapability} />}
    </>
  );
}
