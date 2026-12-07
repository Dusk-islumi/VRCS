import { useTranslation } from "react-i18next";

export interface ModelRatings {
  accuracy: 1 | 2 | 3 | 4 | 5;
  speed: 1 | 2 | 3 | 4 | 5;
  memory: 1 | 2 | 3 | 4 | 5;
}

export type ModelCapabilityTagKey =
  | "local"
  | "cpu"
  | "cpuGpu"
  | "supportsContext"
  | "noContext"
  | "balanced"
  | "enToZh"
  | "multilingual"
  | "enOnly"
  | "jaOnly"
  | "streaming"
  | "highAccuracy";

function RatingDots({ label, score }: { label: string; score: number }) {
  return (
    <span className="mod-model-rating-item" aria-label={`${label}: ${score}/5`}>
      <span className="mod-model-rating-label">{label}</span>
      <span className="mod-model-rating-dots" aria-hidden="true">
        {[1, 2, 3, 4, 5].map((index) => (
          <i key={index} className={index <= score ? "filled" : ""} />
        ))}
      </span>
    </span>
  );
}

export function ModelCapabilityBadges({
  tags,
  ratings,
}: {
  tags: readonly ModelCapabilityTagKey[];
  ratings?: ModelRatings;
}) {
  const { t } = useTranslation();
  return (
    <div className="mod-model-capability-meta">
      {tags.length > 0 && (
        <div className="mod-model-tag-list">
          {tags.map((tag) => (
            <span key={tag} className={`mod-model-tag tag-${tag}`}>
              {t(`modModels.tags.${tag}`)}
            </span>
          ))}
        </div>
      )}
      {ratings && (
        <div className="mod-model-ratings">
          <RatingDots label={t("modModels.ratings.accuracy")} score={ratings.accuracy} />
          <RatingDots label={t("modModels.ratings.speed")} score={ratings.speed} />
          <RatingDots label={t("modModels.ratings.memory")} score={ratings.memory} />
        </div>
      )}
    </div>
  );
}
