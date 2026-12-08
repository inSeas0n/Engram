export const EPHEMERAL_LIVE_MINUTES = 15;
export const EPHEMERAL_LIVE_MS = EPHEMERAL_LIVE_MINUTES * 60 * 1000;

export function getLiveUntilRemainingMs(
  liveUntil: string | null | undefined,
  nowMs = Date.now(),
): number {
  if (!liveUntil) return 0;
  const ts = Date.parse(liveUntil);
  if (Number.isNaN(ts)) return 0;
  return Math.max(0, ts - nowMs);
}

export function isEphemeralLive(
  note: { live: boolean; liveUntil?: string | null } | null | undefined,
  nowMs = Date.now(),
): boolean {
  if (!note || note.live) return false;
  return getLiveUntilRemainingMs(note.liveUntil, nowMs) > 0;
}

export function isEffectivelyLive(
  note: { live: boolean; liveUntil?: string | null } | null | undefined,
  nowMs = Date.now(),
): boolean {
  if (!note) return false;
  return note.live || getLiveUntilRemainingMs(note.liveUntil, nowMs) > 0;
}

export function formatCountdownBadge(remainingMs: number): string {
  if (remainingMs <= 0) return '0s';
  if (remainingMs >= 60_000) {
    return `${Math.ceil(remainingMs / 60_000)}m`;
  }
  return `${Math.ceil(remainingMs / 1000)}s`;
}

export function computeEphemeralLiveUntilIso(
  nowMs = Date.now(),
  minutes = EPHEMERAL_LIVE_MINUTES,
): string {
  const clamped = Math.min(240, Math.max(1, Math.round(minutes)));
  return new Date(nowMs + clamped * 60 * 1000).toISOString();
}
