import { expect, test } from "nsh/test";
import type { HarnessState } from "alphaio-byok/native";
import { buildDiagnosis, diagnosisSummaryTone } from "./diagnosis";
import { defaultGrokCliSettings } from "./GrokCliSettings";

const harness = (over: Partial<HarnessState> = {}): HarnessState => ({
  platform: "macos",
  ca: "ready",
  integration: "enabled",
  settingsApplied: true,
  proxyUrl: "http://127.0.0.1:61613",
  proxyPort: 61613,
  preferredProxyPort: null,
  dataDir: "/tmp",
  caInstallCommand: null,
  agentsWindow: {
    state: "notFound",
    targetPaths: [],
    pendingAction: null,
    manualCommand: null,
    canRunInTerminal: false,
    canOpenAppManagement: false,
  },
  grokCli: {
    supported: false,
    installed: false,
    rcPath: null,
    command: "",
    directOverride: false,
    settings: defaultGrokCliSettings,
  },
  ...over,
});

test("untrusted CA fails", () => {
  const checks = buildDiagnosis({
    harness: harness({
      ca: "untrusted",
      integration: "disabled",
      settingsApplied: false,
      proxyUrl: null,
    }),
    providers: null,
    calls: null,
    models: null,
  });
  expect(diagnosisSummaryTone(checks)).toBe("fail");
  expect(checks.find((c) => c.id === "ca")?.tone).toBe("fail");
});

test("enabled takeover with no providers fails provider check", () => {
  const checks = buildDiagnosis({
    harness: harness(),
    providers: { providers: [] },
    calls: {
      calls: [],
      detailed: false,
      storage: { callCount: 0, requestCount: 0, chunkCount: 0 },
      degraded: false,
    },
    models: null,
  });
  expect(checks.find((c) => c.id === "takeover")?.tone).toBe("pass");
  expect(checks.find((c) => c.id === "provider")?.tone).toBe("fail");
  expect(checks.find((c) => c.id === "calls")?.tone).toBe("info");
  expect(diagnosisSummaryTone(checks)).toBe("fail");
});
