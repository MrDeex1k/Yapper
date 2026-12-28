/** Participant IDs are server-issued UUIDs. Use the same final hex digit on every client. */
export function avatarTone(id: string) {
  const digit = Number.parseInt(id.slice(-1), 16);
  return Number.isNaN(digit) ? undefined : digit % 4;
}
