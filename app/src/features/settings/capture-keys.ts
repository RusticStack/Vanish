const TRY = "Try a shortcut such as Ctrl+Shift+9.";

/** What is said when the system does not give the shortcut to the app. */
export const TAKEN = `This shortcut is already used by the system or another app. ${TRY}`;

/** Why a shortcut cannot be heard in every program; null when it can. `used` is what Vanish itself has on it. */
export function refusal(keys: string, used: string | null): string | null {
  const parts = keys.split("+");
  // One key held is what programs themselves use: Ctrl+C, or Shift for a capital letter.
  const enough = parts.length > 2 || (parts.length === 2 && /^f\d+$/.test(parts[1]!));
  if (!enough) return `Other apps use shortcuts like this one. ${TRY}`;
  return used === null ? null : `Vanish already uses this for "${used}". ${TRY}`;
}
