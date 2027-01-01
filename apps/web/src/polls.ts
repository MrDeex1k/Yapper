import type { Poll } from "@yapper/api";

export const minOptions = 2;
export const maxOptions = 10;
export const maxQuestionLength = 200;
export const maxOptionLength = 80;
/** The second click of a pair is not a change of mind, even if the first vote is already saved. */
export const doubleClickTime = 500;
/** An option stays short; the list of votes names everyone. */
const shownNames = 3;

export function pollTotals(poll: Poll) {
  return {
    votes: poll.options.reduce((total, option) => total + option.voters.length, 0),
    people: poll.voters.length,
  };
}

export function voterNames(voters: Poll["voters"], indices: number[]) {
  const rest = indices.length - shownNames;
  const names = indices.slice(0, shownNames).map((index) => voters[index]?.nickname);
  return names.join(", ") + (rest > 0 ? `, +${rest}` : "");
}

/** Pasted tabs become spaces, because the server accepts only plain lines. */
export function plainLine(text: string) {
  return text.replace(/\r\n|[\p{Cc}\p{Zl}\p{Zp}]/gu, " ").trim();
}

export function checkPoll(question: string, options: { text: string }[]) {
  const normalized = plainLine(question);
  const questionTooLong = Array.from(normalized).length > maxQuestionLength;
  const filled: string[] = [];
  const first = new Map<string, number>();
  const invalid = new Set<number>();
  let duplicate = false;
  let tooLong = questionTooLong;
  let lastFilled = false;
  for (const [index, option] of options.entries()) {
    const text = plainLine(option.text);
    lastFilled = text !== "";
    if (!text) continue;
    filled.push(text);
    if (Array.from(text).length > maxOptionLength) {
      tooLong = true;
      invalid.add(index);
    }
    const key = text.normalize("NFC").replaceAll("İ", "i").toLowerCase().replaceAll("ς", "σ");
    const previous = first.get(key);
    if (previous === undefined) first.set(key, index);
    else {
      duplicate = true;
      invalid.add(previous);
      invalid.add(index);
    }
  }
  return { normalized, filled, invalid, duplicate, questionTooLong, tooLong, lastFilled };
}
