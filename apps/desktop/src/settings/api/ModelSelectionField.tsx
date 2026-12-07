import { useEffect, useRef, useState, type ReactNode } from "react";
import { Cloud, Cpu, Pencil, RefreshCw } from "lucide-react";
import { useTranslation } from "react-i18next";

import {
  isLocalTranslationBackend,
  localBackendLabel,
  NLLB_LOCAL_MODEL_ID,
  OPUS_MT_LOCAL_MODEL_ID,
} from "../../mod/translation/local-backends";
import { profileSupportsCapability } from "../../providers/provider-catalog";
import type { ApiCapability, ApiProfileView } from "../../providers/types";
import { DropdownField, EditableDropdownField } from "../../shared/ui/DropdownField";
import { InlineAlert } from "../../shared/ui/InlineAlert";
import {
  switchTranslationBackend,
  switchTranslationProfile,
  selectTranslationModel,
  translationModels,
  updateTranslationModel,
} from "../../translation/translation-model-selection";
import { normalizeReasoningControlForModel } from "../../translation/translation-thinking";
import type { ReasoningSetting } from "../../translation/translation-thinking";
import { SettingsDialog } from "../components/SettingsDialog";
import { useProfileModels } from "../hooks/useProfileModels";
import {
  isLocalLlamaProfile,
  localLlamaModelsForCapability,
  MANAGED_LLAMA_PROFILE_ID,
  useLocalLlamaModels,
  type CustomLocalModelView,
} from "../local-llama-api";
import { defaultBindingNeedsModel, resolveModelSelection } from "../model-selection";
import { ReasoningControlField } from "../ReasoningControlField";
import type { ModelBinding, ModelSelection, TranslationTargetSettings } from "../types";
import { visionModels } from "../vision-settings";
import { CapabilityNotice, usePlatformCapabilities } from "../../core-client/capabilities";

const PLAMO_LOCAL_OPTION_VALUE = "__plamo_local__";
const OPUS_MT_LOCAL_OPTION_VALUE = "__opus_mt_local__";
const NLLB_LOCAL_OPTION_VALUE = "__nllb_local__";

export interface ModelChoice extends ModelSelection {
  thinking_enabled?: boolean;
  reasoning_control?: ReasoningSetting | null;
}

function isLocalBinding(
  capability: ApiCapability,
  value: Pick<ModelBinding, "backend" | "profile_id">,
): boolean {
  if (capability === "text_translation" && isLocalTranslationBackend(value.backend)) {
    return true;
  }
  return (value.backend ?? "api") === "api" && value.profile_id === MANAGED_LLAMA_PROFILE_ID;
}

export function modelBindingLabel(
  value: ModelBinding,
  profiles: ApiProfileView[],
  empty: string,
  localModels: CustomLocalModelView[] = [],
): string {
  const localLabel = localBackendLabel(value.backend, value.model);
  if (localLabel) return localLabel;
  if (!value.profile_id) return empty;
  const profile = profiles.find((item) => item.id === value.profile_id);
  const modelLabel = value.profile_id === MANAGED_LLAMA_PROFILE_ID
    ? (localModels.find((item) => item.id === value.model)?.name ?? value.model)
    : value.model;
  const profileLabel = profile?.name ?? (
    value.profile_id === MANAGED_LLAMA_PROFILE_ID ? "Local llama.cpp" : value.profile_id
  );
  return [profileLabel, modelLabel].filter(Boolean).join(" / ");
}

export function ModelSourceToggle({ useDefaultModel, label, onChange }: {
  useDefaultModel: boolean;
  label: string;
  onChange: (useDefaultModel: boolean) => void;
}) {
  const { t } = useTranslation();
  return <div className="theme-toggle-group model-source-toggle" role="group" aria-label={label}>
    {([
      [true, t("settings.modelAssignments.followingDefault")],
      [false, t("settings.modelAssignments.independent")],
    ] as const).map(([value, text]) => <button key={String(value)} type="button"
      aria-pressed={useDefaultModel === value} className={useDefaultModel === value ? "active" : ""}
      onClick={() => onChange(value)}>{text}</button>)}
  </div>;
}

function ModelBackendToggle({
  capability,
  value,
  profiles,
  localModels,
  disabled = false,
  iconOnly = false,
  onChange,
}: {
  capability: ApiCapability;
  value: ModelChoice;
  profiles: ApiProfileView[];
  localModels: CustomLocalModelView[];
  disabled?: boolean;
  iconOnly?: boolean;
  onChange: (value: ModelChoice) => void;
}) {
  const { t } = useTranslation();
  const { core } = usePlatformCapabilities();
  const isLocal = isLocalBinding(capability, value);
  const cloudBinding = useRef<ModelBinding | null>(
    !isLocal ? { backend: "api", profile_id: value.profile_id, model: value.model } : null,
  );
  const localBinding = useRef<ModelBinding | null>(
    isLocal ? { backend: value.backend ?? "api", profile_id: value.profile_id, model: value.model } : null,
  );
  const cloudProfiles = profiles.filter(
    (profile) => profileSupportsCapability(profile, capability) && !isLocalLlamaProfile(profile),
  );
  const eligibleLocal = localLlamaModelsForCapability(localModels, capability);
  const localSupported = capability === "text_translation"
    ? true
    : Boolean(core?.inference.local_llama.supported);
  const localUnavailableTitle = !localSupported
    ? t(
      capability === "text_translation"
        ? "platform.local_translation_unavailable"
        : "platform.local_llama_unavailable",
    )
    : undefined;

  return <div className={`theme-toggle-group translation-backend-toggle${iconOnly ? " icon-only" : ""}`}
    role="group" aria-label={t("settings.translation.backend")}>
    {(["cloud", "local"] as const).map((mode) => {
      const active = (mode === "local") === isLocal;
      const label = t(`settings.modelAssignments.backends.${mode}`);
      return <button key={mode} type="button" aria-label={label}
        aria-pressed={active}
        className={active ? "active" : ""}
        disabled={disabled || (mode === "local" && !localSupported)}
        title={mode === "local" ? localUnavailableTitle : undefined}
        data-tooltip={iconOnly ? label : undefined}
        onClick={() => {
          if (active) return;
          if (mode === "local") {
            cloudBinding.current = {
              backend: "api",
              profile_id: value.profile_id,
              model: value.model,
            };
            const remembered = localBinding.current;
            const rememberedValid = remembered && (
              (capability === "text_translation" && isLocalTranslationBackend(remembered.backend))
              || (Boolean(remembered.model.trim()) && eligibleLocal.some((item) => item.id === remembered.model))
            );
            if (rememberedValid) {
              if (capability === "text_translation" && isLocalTranslationBackend(remembered.backend)) {
                if (remembered.backend === "opus_mt_local") {
                  onChange({
                    ...switchTranslationBackend(value, "opus_mt_local"),
                    model: remembered.model || NLLB_LOCAL_MODEL_ID,
                    ...("thinking_enabled" in value ? { thinking_enabled: false, reasoning_control: null } : {}),
                  });
                } else {
                  onChange(switchTranslationBackend(value, "plamo_local"));
                }
              } else {
                onChange({
                  ...value,
                  ...remembered,
                  backend: "api",
                  ...("thinking_enabled" in value ? { reasoning_control: null } : {}),
                });
              }
              return;
            }
            if (capability === "text_translation") {
              if (core?.inference.local_translation.supported) {
                onChange(switchTranslationBackend(value, "plamo_local"));
              } else {
                onChange({
                  ...switchTranslationBackend(value, "opus_mt_local"),
                  model: NLLB_LOCAL_MODEL_ID,
                  ...("thinking_enabled" in value ? { thinking_enabled: false, reasoning_control: null } : {}),
                });
              }
              return;
            }
            onChange({
              ...value,
              backend: "api",
              profile_id: MANAGED_LLAMA_PROFILE_ID,
              model: eligibleLocal[0]?.id ?? "",
              ...("thinking_enabled" in value ? { reasoning_control: null } : {}),
            });
          } else {
            localBinding.current = {
              backend: value.backend ?? "api",
              profile_id: value.profile_id,
              model: value.model,
            };
            const remembered = cloudBinding.current;
            const rememberedValid = remembered && Boolean(
              remembered.profile_id && cloudProfiles.some((profile) => profile.id === remembered.profile_id),
            );
            onChange({
              ...value,
              ...(rememberedValid ? remembered : {
                backend: "api",
                profile_id: cloudProfiles[0]?.id ?? null,
                model: "",
              }),
              backend: "api",
              ...("thinking_enabled" in value ? { reasoning_control: null } : {}),
            });
          }
        }}>
        {iconOnly ? (mode === "cloud" ? <Cloud size={14} /> : <Cpu size={14} />) : label}
      </button>;
    })}
  </div>;
}

export function DefaultModelEditor({ title, icon, value, profiles, capability, onChange }: {
  title: string;
  icon?: ReactNode;
  value: ModelBinding;
  profiles: ApiProfileView[];
  capability: ApiCapability;
  onChange: (value: ModelBinding) => void;
}) {
  const localCatalog = useLocalLlamaModels();
  const [pending, setPending] = useState<{ binding: ModelBinding; autoSelect: boolean } | null>(null);
  const displayed = pending?.binding ?? value;
  const apply = (next: ModelChoice, fromModeSwitch = false) => {
    const binding = {
      backend: next.backend ?? "api",
      profile_id: next.profile_id,
      model: next.model.trim(),
    } satisfies ModelBinding;
    if (
      defaultBindingNeedsModel(capability, binding, profiles)
      || (fromModeSwitch && !isLocalBinding(capability, binding) && !binding.profile_id)
    ) {
      const autoSelect = (capability === "text_translation" || capability === "text_generation")
        && !isLocalBinding(capability, binding)
        && (binding.profile_id !== displayed.profile_id
          || binding.backend !== (displayed.backend ?? "api"));
      setPending({ binding, autoSelect });
      return;
    }
    setPending(null);
    onChange(binding);
  };
  return <section className="system-settings-group model-default-card">
    <div className="section-heading model-default-heading">
      <div>{icon}<h3>{title}</h3>
        <ModelBackendToggle
          iconOnly
          capability={capability}
          value={displayed}
          profiles={profiles}
          localModels={localCatalog.models}
          onChange={(next) => apply(next, true)}
        />
      </div>
    </div>
    <ModelBindingEditor
      value={displayed}
      profiles={profiles}
      localModels={localCatalog.models}
      localLoading={localCatalog.loading}
      capability={capability}
      autoSelectModel={Boolean(pending?.autoSelect)}
      hideBackend
      onChange={(next) => apply(next, false)}
    />
  </section>;
}

export function ModelBindingEditor({
  value,
  profiles,
  localModels: localModelsProp,
  localLoading: localLoadingProp,
  capability,
  disabled = false,
  hideBinding = false,
  hideBackend = false,
  autoSelectModel = false,
  floatingLayer = "page",
  onChange,
}: {
  value: ModelChoice;
  profiles: ApiProfileView[];
  localModels?: CustomLocalModelView[];
  localLoading?: boolean;
  capability: ApiCapability;
  disabled?: boolean;
  hideBinding?: boolean;
  hideBackend?: boolean;
  autoSelectModel?: boolean;
  floatingLayer?: "page" | "dialog";
  onChange: (value: ModelChoice) => void;
}) {
  const { t } = useTranslation();
  const { core } = usePlatformCapabilities();
  const ownLocalCatalog = useLocalLlamaModels(localModelsProp === undefined);
  const localModels = localModelsProp ?? ownLocalCatalog.models;
  const localLoading = localLoadingProp ?? ownLocalCatalog.loading;

  const local = isLocalBinding(capability, value);
  const builtinLocalTranslation = capability === "text_translation" && isLocalTranslationBackend(value.backend);
  const plamoLocal = capability === "text_translation" && value.backend === "plamo_local";
  const opusMtLocal = capability === "text_translation" && value.backend === "opus_mt_local";
  const localLlamaSelected = local && !builtinLocalTranslation;
  const compatible = profiles.filter((profile) => profileSupportsCapability(profile, capability));
  const cloudProfiles = compatible.filter((profile) => !isLocalLlamaProfile(profile));
  const localLlamaProfile = compatible.find((profile) => isLocalLlamaProfile(profile));
  const eligibleLocal = localLlamaModelsForCapability(localModels, capability);
  const selectedLocalModel = localLlamaSelected
    ? localModels.find((item) => item.id === value.model)
    : undefined;
  const selected = !local
    ? cloudProfiles.find((profile) => profile.id === value.profile_id)
    : localLlamaSelected
      ? localLlamaProfile
      : undefined;
  const usesCloudModels = !local
    && (capability !== "text_translation" || Boolean(selected?.capabilities.supports_model_listing));
  const catalog = useProfileModels(selected, (usesCloudModels || localLlamaSelected) && !disabled);
  const models = capability === "image_understanding"
    ? visionModels(selected?.provider, { models: catalog.models, model_details: catalog.modelDetails })
    : translationModels(catalog.models, catalog.modelDetails);
  const unavailable = !local && Boolean(value.profile_id && !selected);
  const missingLocalModelFile = Boolean(
    localLlamaSelected && !localLoading && selectedLocalModel && selectedLocalModel.status === "missing",
  );
  const missingLocalRegistryEntry = Boolean(
    localLlamaSelected && !localLoading && value.model && !selectedLocalModel,
  );

  useEffect(() => {
    if (!autoSelectModel || local || !selected?.capabilities.supports_model_listing
      || value.model.trim() || catalog.loading || catalog.error || !models.length) return;
    const model = selectTranslationModel(selected.provider, models, "", catalog.modelDetails);
    if (model) onChange({ ...value, model });
  }, [
    autoSelectModel,
    catalog.error,
    catalog.loading,
    catalog.modelDetails,
    local,
    models,
    onChange,
    selected,
    value,
  ]);

  const localOptions = capability === "text_translation"
    ? [
        {
          value: PLAMO_LOCAL_OPTION_VALUE,
          label: t("modTranslation.localModels.plamo"),
          description: "PLaMo · CPU / GPU",
          disabled: !core?.inference.local_translation.supported,
        },
        {
          value: OPUS_MT_LOCAL_OPTION_VALUE,
          label: t("modTranslation.localModels.opusMt"),
          description: "OPUS-MT · CPU (en→zh)",
        },
        {
          value: NLLB_LOCAL_OPTION_VALUE,
          label: t("modTranslation.localModels.nllb"),
          description: "NLLB-200 · CPU",
        },
        ...eligibleLocal.map((item) => ({
          value: item.id,
          label: item.name,
          description: [
            item.metadata.quantization,
            "llama.cpp",
            item.status === "missing" ? t("settings.localLlama.missingBadge") : null,
          ].filter(Boolean).join(" · "),
        })),
        ...(!builtinLocalTranslation && value.model && !eligibleLocal.some((item) => item.id === value.model)
          ? [{
              value: value.model,
              label: value.model,
              description: t("settings.modelAssignments.unavailable"),
            }]
          : []),
      ]
    : [
        { value: "", label: t("settings.modelAssignments.selectLocalModel") },
        ...eligibleLocal.map((item) => ({
          value: item.id,
          label: item.name,
          description: [
            item.metadata.architecture,
            item.metadata.quantization,
            item.status === "missing" ? t("settings.localLlama.missingBadge") : "llama.cpp",
          ].filter(Boolean).join(" · "),
        })),
        ...(value.model && !eligibleLocal.some((item) => item.id === value.model)
          ? [{
              value: value.model,
              label: value.model,
              description: t("settings.modelAssignments.unavailable"),
            }]
          : []),
      ];

  const selectedLocalOption = plamoLocal
    ? PLAMO_LOCAL_OPTION_VALUE
    : opusMtLocal
      ? (value.model === NLLB_LOCAL_MODEL_ID ? NLLB_LOCAL_OPTION_VALUE : OPUS_MT_LOCAL_OPTION_VALUE)
      : value.model;

  return <div className="model-binding-editor" data-backend={local ? "local" : "api"}>
    {!hideBinding && !hideBackend && <div className="field model-backend-field">
      <span>{t("settings.translation.backend")}</span>
      <ModelBackendToggle
        iconOnly
        capability={capability}
        value={value}
        profiles={profiles}
        localModels={localModels}
        disabled={disabled}
        onChange={onChange}
      />
    </div>}
    {local && !hideBinding && <div className="field">
      <span>{t("settings.modelAssignments.localModel")}</span>
      <DropdownField
        label={t("settings.modelAssignments.localModel")}
        value={selectedLocalOption}
        floating
        floatingLayer={floatingLayer}
        disabled={disabled}
        options={localOptions}
        onChange={(selectedValue) => {
          if (capability === "text_translation" && selectedValue === PLAMO_LOCAL_OPTION_VALUE) {
            onChange(switchTranslationBackend(value, "plamo_local"));
            return;
          }
          if (capability === "text_translation" && selectedValue === OPUS_MT_LOCAL_OPTION_VALUE) {
            onChange({
              ...switchTranslationBackend(value, "opus_mt_local"),
              model: OPUS_MT_LOCAL_MODEL_ID,
              ...("thinking_enabled" in value ? { thinking_enabled: false, reasoning_control: null } : {}),
            });
            return;
          }
          if (capability === "text_translation" && selectedValue === NLLB_LOCAL_OPTION_VALUE) {
            onChange({
              ...switchTranslationBackend(value, "opus_mt_local"),
              model: NLLB_LOCAL_MODEL_ID,
              ...("thinking_enabled" in value ? { thinking_enabled: false, reasoning_control: null } : {}),
            });
            return;
          }
          onChange({
            ...value,
            backend: "api",
            profile_id: MANAGED_LLAMA_PROFILE_ID,
            model: selectedValue,
            ...("thinking_enabled" in value ? { reasoning_control: null } : {}),
          });
        }}
      />
      {builtinLocalTranslation && (
        <small className="settings-field-note">
          {plamoLocal
            ? t("modTranslation.localModelHints.plamo")
            : value.model === NLLB_LOCAL_MODEL_ID
              ? t("modTranslation.localModelHints.nllb")
              : t("modTranslation.localModelHints.opusMt")}
        </small>
      )}
    </div>}

    {local && !opusMtLocal && (
      <CapabilityNotice
        capability={plamoLocal ? core?.inference.local_translation : core?.inference.local_llama}
      />
    )}

    {localLlamaSelected && !localLoading && eligibleLocal.length === 0 && (
      <small>
        {t(
          capability === "image_understanding"
            ? "settings.modelAssignments.noLocalVisionModels"
            : "settings.modelAssignments.noLocalModels",
        )}
      </small>
    )}

    {missingLocalRegistryEntry && (
      <InlineAlert tone="warning" compact role="status" className="api-model-catalog-error">
        {t("settings.modelAssignments.unavailable")}
      </InlineAlert>
    )}

    {missingLocalModelFile && (
      <InlineAlert tone="warning" compact role="status" className="api-model-catalog-error">
        {t("settings.localLlama.missingBadge")}
      </InlineAlert>
    )}
    {!local && !hideBinding && <div className="field">
      <span>{t("settings.translation.profile")}</span>
      <DropdownField label={t("settings.translation.profile")} value={value.profile_id ?? ""}
        floating floatingLayer={floatingLayer} searchable disabled={disabled}
        options={[
          { value: "", label: t("settings.modelAssignments.selectProfile") },
          ...cloudProfiles.map((profile) => ({ value: profile.id, label: profile.name, description: profile.provider_display_name })),
          ...(unavailable ? [{ value: value.profile_id!, label: modelBindingLabel(value, profiles, "", localModels),
            description: t("settings.modelAssignments.unavailable") }] : []),
        ]}
        onChange={(profile_id) => {
          const next = cloudProfiles.find((profile) => profile.id === profile_id);
          onChange("target_language" in value && next
            ? { ...switchTranslationProfile(value as TranslationTargetSettings, next), reasoning_control: null }
            : { ...value, profile_id: profile_id || null, model: "",
              ...("thinking_enabled" in value ? { reasoning_control: null } : {}) });
        }} />
    </div>}
    {!local && !hideBinding && usesCloudModels && <div className="field">
      <span>{t("settings.translation.model")}</span>
      <div className="translation-model-input-row">
        <EditableDropdownField label={t("settings.translation.model")} value={value.model}
          floating floatingLayer={floatingLayer} commitOnBlur disabled={disabled || !selected}
          placeholder={t("settings.translation.manualModel")}
          optionsDisabled={catalog.loading}
          options={models.map((model) => ({ value: model, label: model }))}
          onChange={(model) => onChange({ ...("target_language" in value
            ? updateTranslationModel(value as TranslationTargetSettings, model.trim()) : { ...value, model: model.trim() }),
            ...("thinking_enabled" in value ? { reasoning_control: normalizeReasoningControlForModel(
              selected?.provider, model.trim(), value.reasoning_control, catalog.modelDetails[model.trim()],
            ) } : {}) })} />
        <button className="api-row-icon-button" type="button"
          aria-label={t("settings.apiManagement.refreshModels")} data-tooltip={t("settings.apiManagement.refreshModels")}
          disabled={disabled || !selected || catalog.loading} onClick={() => void catalog.refresh()}>
          <RefreshCw size={15} className={catalog.loading ? "spin" : undefined} />
        </button>
      </div>
    </div>}
    {!local && unavailable && (
      <InlineAlert tone="warning" compact role="status" className="api-model-catalog-error">
        {t("settings.modelAssignments.unavailable")}
      </InlineAlert>
    )}
    {!local && selected && selected.capabilities.requires_api_key && !selected.credential.configured && (
      <InlineAlert tone="error" compact className="api-model-catalog-error">
        {t("settings.apiManagement.validation.apiKey")}
      </InlineAlert>
    )}
    {!local && catalog.error && (
      <InlineAlert tone="error" compact className="api-model-catalog-error">
        {catalog.error}
      </InlineAlert>
    )}
    {!local && usesCloudModels && selected && !catalog.loading && !catalog.error && !models.length
      && <small>{t("settings.apiManagement.modelsUnavailable")}</small>}
    {(!local || (localLlamaSelected && selected)) && "thinking_enabled" in value && (
      <ReasoningControlField
        provider={selected?.provider}
        model={value.model}
        details={catalog.modelDetails[value.model]}
        thinkingEnabled={value.thinking_enabled ?? false}
        value={value.reasoning_control}
        disabled={disabled || !selected}
        floatingLayer={floatingLayer}
        onChange={(patch) => onChange({ ...value, ...patch })}
      />
    )}
  </div>;
}

export function ModelSelectionField({ label, dialogLabel, icon, code, value, fallback, profiles, capability, disabled = false, onChange }: {
  label: string;
  dialogLabel?: string;
  icon?: ReactNode;
  code?: string;
  value: ModelChoice;
  fallback: ModelBinding;
  profiles: ApiProfileView[];
  capability: ApiCapability;
  disabled?: boolean;
  onChange: (value: ModelChoice) => void;
}) {
  const { t } = useTranslation();
  const localCatalog = useLocalLlamaModels();
  const [open, setOpen] = useState(false);
  const [draft, setDraft] = useState(value);
  const triggerRef = useRef<HTMLButtonElement>(null);

  const resolved = resolveModelSelection(value, fallback);
  const eligibleLocal = localLlamaModelsForCapability(localCatalog.models, capability);
  const resolvedLocal = isLocalBinding(capability, resolved);
  const resolvedBuiltinLocal = capability === "text_translation" && isLocalTranslationBackend(resolved.backend);
  const resolvedLocalModel = resolvedLocal && !resolvedBuiltinLocal
    ? eligibleLocal.find((item) => item.id === resolved.model)
    : undefined;
  const profile = profiles.find((item) => item.id === resolved.profile_id);
  const unavailable = resolvedBuiltinLocal
    ? false
    : resolvedLocal
      ? !localCatalog.loading && (!resolvedLocalModel || resolvedLocalModel.status === "missing")
      : Boolean(resolved.profile_id && (!profile || !profileSupportsCapability(profile, capability)
        || (profile.status && profile.status !== "ready")));

  const draftResolved = resolveModelSelection(draft, fallback);
  const draftLocal = isLocalBinding(capability, draftResolved);
  const draftBuiltinLocal = capability === "text_translation" && isLocalTranslationBackend(draftResolved.backend);
  const draftProfile = profiles.find((item) => item.id === draftResolved.profile_id);
  const modelRequired = !draftLocal && (capability !== "text_translation" || draftProfile?.capabilities.supports_model_listing);
  const canSave = draftBuiltinLocal || (draftLocal
    ? Boolean(draftResolved.model.trim() && eligibleLocal.some((item) => item.id === draftResolved.model))
    : Boolean(draftProfile && profileSupportsCapability(draftProfile, capability)
      && (!modelRequired || draftResolved.model.trim())));

  const changeSource = (useDefaultModel: boolean) => setDraft({ ...draft, ...draftResolved, use_default_model: useDefaultModel });
  const targetTitle = dialogLabel ?? label;
  return <div className="model-selection-field">
    <div className="model-selection-copy">
      <div className="model-selection-identity">
        {icon && <span className="model-selection-icon" aria-hidden="true">{icon}</span>}
        <div className="model-selection-title">
          <strong>{label}</strong>
          {code && <code className="model-selection-code">{code}</code>}
        </div>
      </div>
      <div className="model-selection-summary">
        <span className={unavailable ? "api-model-catalog-error" : (!resolved.profile_id && !resolvedBuiltinLocal) ? "model-selection-unconfigured" : undefined}>
          {modelBindingLabel(resolved, profiles, t("settings.apiManagement.notConfigured"), localCatalog.models)}
        </span>
        <div className="model-selection-badges">
          <small className={`model-selection-badge ${value.use_default_model ? "default" : "independent"}`}>
            {t(`settings.modelAssignments.${value.use_default_model ? "followingDefault" : "independent"}`)}
          </small>
          {unavailable && <small className="model-selection-badge error">{t("settings.modelAssignments.unavailable")}</small>}
        </div>
      </div>
    </div>
    <button ref={triggerRef} className="secondary-button model-selection-change" type="button" disabled={disabled}
      aria-label={`${t("common.edit")} · ${targetTitle}`} data-tooltip={t("settings.modelAssignments.changeModel")}
      onClick={() => { setDraft(value); setOpen(true); }}><Pencil size={14} /><span>{t("common.edit")}</span></button>
    <SettingsDialog open={open} label={targetTitle} saving={false} returnFocusRef={triggerRef} autoFocus
      className="model-selection-dialog" onClose={() => setOpen(false)}>
      <div className="model-selection-dialog-shell">
        <div className="model-selection-dialog-heading">
          <strong>{targetTitle}</strong>
        </div>
        <div className="model-selection-dialog-body" data-floating-boundary>
          <div className="model-source-row">
            <h3 className="model-source-heading">{t("settings.modelAssignments.source")}</h3>
            <ModelSourceToggle useDefaultModel={Boolean(draft.use_default_model)}
              label={t("settings.modelAssignments.source")} onChange={changeSource} />
          </div>
          {draft.use_default_model && <div className="model-selection-inherited-card">
            <span>{t("settings.modelAssignments.followingDefault")}</span>
            <strong>{modelBindingLabel(fallback, profiles, t("settings.apiManagement.notConfigured"), localCatalog.models)}</strong>
          </div>}
          {(!draft.use_default_model || "thinking_enabled" in draft) && <ModelBindingEditor value={draftResolved}
            profiles={profiles} localModels={localCatalog.models} localLoading={localCatalog.loading}
            capability={capability} hideBinding={draft.use_default_model}
            floatingLayer="dialog" onChange={setDraft} />}
        </div>
        <div className="model-default-actions model-selection-dialog-actions">
          <button className="secondary-button" type="button" onClick={() => setOpen(false)}>{t("common.cancel")}</button>
          <button className="primary-button" type="button"
            disabled={!canSave}
            onClick={() => { onChange(draftResolved); setOpen(false); }}>{t("common.save")}</button>
        </div>
      </div>
    </SettingsDialog>
  </div>;
}
