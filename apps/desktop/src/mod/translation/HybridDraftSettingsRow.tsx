import { useTranslation } from "react-i18next";

import type { TranslationBackend } from "../../settings/types";
import { OPUS_MT_LOCAL_MODEL_ID } from "./local-backends";

export function ModTranslationRouteHint({
  backend,
  model,
}: {
  backend?: TranslationBackend;
  model?: string | null;
}) {
  const { t } = useTranslation();
  if (backend !== "opus_mt_local" || model !== OPUS_MT_LOCAL_MODEL_ID) return null;
  return (
    <div className="translation-live-route-hint" role="note">
      <strong>OPUS-MT (en→zh)</strong>
      <small>{t("settings.translation.opusMtMicRouteHint")}</small>
    </div>
  );
}
