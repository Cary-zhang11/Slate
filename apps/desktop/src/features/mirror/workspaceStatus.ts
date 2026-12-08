export interface MirrorWorkspaceStatus {
  serial: string | null;
  phase: "idle" | "connecting" | "ready" | "retrying" | "failed" | "unsupported";
  frameReady: boolean;
  controlReady: boolean | null;
  renderer: string | null;
  profile: { maxSize: number; maxFps: number; bitRate: number } | null;
  error: string | null;
}
