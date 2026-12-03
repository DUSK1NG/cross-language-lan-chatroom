export const joinCodeLength = 4;

/** What the server accepts: four ASCII letters or digits, matched without regard to case. */
export function normalizeJoinCode(value: string): string {
  return value.replace(/[^A-Za-z0-9]/g, '').toUpperCase().slice(0, joinCodeLength);
}

export function formatCountdown(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds));
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}`;
}
