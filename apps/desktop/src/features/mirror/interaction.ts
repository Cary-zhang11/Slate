export interface MirrorRequestEvent {
  requestId: string;
}

export function acceptsMirrorEvent(current: string | null, event: MirrorRequestEvent | null): boolean {
  return current !== null && event?.requestId === current;
}

export function isMirrorInputTarget(streamingSerial: string | null, selectedSerial: string | null): boolean {
  return streamingSerial !== null && (selectedSerial === null || selectedSerial === streamingSerial);
}

export function planMirrorReconnect(failedSerial: string | null, selectedSerial: string | null, attempts: number):
  { kind: "switch" } | { kind: "retry"; attempt: number } | { kind: "exhausted" } {
  if (selectedSerial !== null && selectedSerial !== failedSerial) return { kind: "switch" };
  if (attempts >= 2) return { kind: "exhausted" };
  return { kind: "retry", attempt: attempts + 1 };
}

export function shouldFocusMirrorFromPopup(
  occurredAtMs: number | undefined,
  lastLocalInteractionAtMs: number,
  localElementHasFocus: boolean
): boolean {
  if (occurredAtMs === undefined || !Number.isFinite(occurredAtMs)) return !localElementHasFocus;
  return occurredAtMs > lastLocalInteractionAtMs;
}

interface MirrorKeyEvent {
  currentTarget: unknown;
  target: unknown;
  key: string;
  defaultPrevented: boolean;
  isComposing: boolean;
  keyCode: number;
}

export function canForwardMirrorKey(enabled: boolean, event: MirrorKeyEvent): boolean {
  // Only the stage itself captures keyboard input. Children and Tab keep their
  // normal desktop behavior, including the ability to leave the stage.
  return enabled && event.target === event.currentTarget && !event.defaultPrevented
    && !event.isComposing && event.keyCode !== 229 && event.key !== "Tab";
}
