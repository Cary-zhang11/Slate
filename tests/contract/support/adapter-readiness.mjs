export const HOST_CAPABILITIES = {
  windows: [
    "media_embed",
    "input",
    "ime",
    "adb_coexistence",
    "package_install"
  ],
  mac: [
    "android_device",
    "android_simulator",
    "ios_device",
    "ios_simulator",
    "media",
    "input",
    "package_install"
  ]
};

export const WINDOWS_NOT_RUN = Object.fromEntries(
  HOST_CAPABILITIES.windows.map(name => [name, { state: "unknown", reason: "NOT_RUN" }])
);

export const MAC_BLIND_DEVELOPMENT = Object.fromEntries(
  HOST_CAPABILITIES.mac.map(name => [name, { state: "unknown", reason: "NOT_RUN" }])
);

export const IOS_TRUST_STATES = [
  { state: "unknown", actionable: false },
  { state: "requires_trust", actionable: true },
  { state: "requires_developer_mode", actionable: true },
  { state: "pairing_required", actionable: true },
  { state: "ready_for_probe", actionable: false }
];

export const SIMULATOR_STATES = [
  { state: "unknown", canDeploy: false },
  { state: "missing_runtime", canDeploy: false },
  { state: "shutdown", canDeploy: false },
  { state: "booting", canDeploy: false },
  { state: "booted", canDeploy: true }
];

export function assertNoReadyClaims(readiness) {
  return Object.values(readiness).every(
    entry => entry.state === "unknown" && entry.reason.includes("NOT_RUN")
  );
}
