/** Counts characters the way people see them, so an emoji is one. */
export function validPassword(password: string) {
  const length = Array.from(password).length;
  return length >= 12 && length <= 128;
}
