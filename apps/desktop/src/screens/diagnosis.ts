import { t } from "nsh/i18n";
import type {
  CallsSnapshot,
  HarnessState,
  ModelsState,
  ProvidersSnapshot,
} from "alphaio-byok/native";

/** One line in the BYOK connection diagnosis checklist. */
export type DiagnosisTone = "pass" | "fail" | "warn" | "info";

export interface DiagnosisCheck {
  id: string;
  tone: DiagnosisTone;
  title: string;
  detail?: string;
}

export interface DiagnosisInput {
  harness: HarnessState;
  providers: ProvidersSnapshot | null;
  calls: CallsSnapshot | null;
  models: ModelsState | null;
}

/** Builds the checklist the takeover dialog shows for "why isn't BYOK working?". */
export function buildDiagnosis(input: DiagnosisInput): DiagnosisCheck[] {
  const { harness, providers, calls, models } = input;
  const checks: DiagnosisCheck[] = [];

  if (harness.ca === "ready") {
    checks.push({ id: "ca", tone: "pass", title: t("takeover.diagnosis.checks.caReady") });
  } else if (harness.ca === "untrusted") {
    checks.push({
      id: "ca",
      tone: "fail",
      title: t("takeover.diagnosis.checks.caUntrusted"),
      detail: t("takeover.diagnosis.checks.caUntrustedDetail"),
    });
  } else if (harness.ca === "missing") {
    checks.push({ id: "ca", tone: "fail", title: t("takeover.diagnosis.checks.caMissing") });
  } else {
    checks.push({ id: "ca", tone: "fail", title: t("takeover.diagnosis.checks.caInvalid") });
  }

  if (harness.integration === "enabled") {
    checks.push({ id: "takeover", tone: "pass", title: t("takeover.diagnosis.checks.takeoverOn") });
  } else if (harness.integration === "degraded") {
    checks.push({
      id: "takeover",
      tone: "fail",
      title: t("takeover.diagnosis.checks.takeoverDegraded"),
      detail: t("takeover.diagnosis.checks.takeoverDegradedDetail"),
    });
  } else {
    checks.push({ id: "takeover", tone: "fail", title: t("takeover.diagnosis.checks.takeoverOff") });
  }

  if (harness.settingsApplied) {
    checks.push({
      id: "settings",
      tone: "pass",
      title: t("takeover.diagnosis.checks.settingsOk", { proxy: harness.proxyUrl ?? "—" }),
    });
  } else if (harness.integration === "enabled") {
    checks.push({
      id: "settings",
      tone: "fail",
      title: t("takeover.diagnosis.checks.settingsMismatch"),
      detail: t("takeover.diagnosis.checks.settingsMismatchDetail"),
    });
  } else {
    checks.push({
      id: "settings",
      tone: "info",
      title: t("takeover.diagnosis.checks.settingsIdle"),
    });
  }

  const custom = (providers?.providers ?? []).filter(
    (p) => p.kind !== "local-magpie" && p.enabled,
  );
  const withModel = custom.filter(
    (p) => p.keys.some((k) => k.enabled) && p.models.some((m) => m.enabled),
  );
  if (withModel.length > 0) {
    const first = withModel[0]!;
    const model = first.models.find((m) => m.enabled)?.id ?? "—";
    checks.push({
      id: "provider",
      tone: "pass",
      title: t("takeover.diagnosis.checks.providerOk", { name: first.name, model }),
    });
  } else if (custom.length > 0) {
    checks.push({
      id: "provider",
      tone: "fail",
      title: t("takeover.diagnosis.checks.providerNoModel"),
    });
  } else {
    checks.push({
      id: "provider",
      tone: "fail",
      title: t("takeover.diagnosis.checks.providerNone"),
    });
  }

  if (models?.hideOfficialModels) {
    checks.push({
      id: "hideOfficial",
      tone: "pass",
      title: t("takeover.diagnosis.checks.hideOfficialOn"),
    });
  } else {
    checks.push({
      id: "hideOfficial",
      tone: "info",
      title: t("takeover.diagnosis.checks.hideOfficialOff"),
      detail: t("takeover.diagnosis.checks.hideOfficialOffDetail"),
    });
  }

  const callCount = calls?.storage.callCount ?? 0;
  if (callCount > 0) {
    checks.push({
      id: "calls",
      tone: "pass",
      title: t("takeover.diagnosis.checks.callsOk", { count: callCount }),
    });
  } else if (harness.integration === "enabled" && withModel.length > 0) {
    checks.push({
      id: "calls",
      tone: "warn",
      title: t("takeover.diagnosis.checks.callsEmpty"),
      detail: t("takeover.diagnosis.checks.callsEmptyDetail"),
    });
  } else {
    checks.push({
      id: "calls",
      tone: "info",
      title: t("takeover.diagnosis.checks.callsIdle"),
    });
  }

  return checks;
}

export function diagnosisSummaryTone(checks: DiagnosisCheck[]): DiagnosisTone {
  if (checks.some((c) => c.tone === "fail")) return "fail";
  if (checks.some((c) => c.tone === "warn")) return "warn";
  return "pass";
}
