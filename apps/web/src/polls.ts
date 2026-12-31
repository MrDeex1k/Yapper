import type { Poll, PollOption } from "@yapper/api";

export const minOptions = 2;
export const maxOptions = 10;
export const maxQuestionLength = 200;
export const maxOptionLength = 80;
/** The second click of a pair is not a change of mind, even if the first vote is already saved. */
export const doubleClickTime = 500;
/** An option stays short; the list of votes names everyone. */
const shownNames = 3;

export function pollTotals(poll: Poll) {
  let votes = 0;
  const voters = new Set<string>();
  for (const option of poll.options) {
    votes += option.voters.length;
    for (const voter of option.voters) voters.add(voter.id);
  }
  return { votes, people: voters.size };
}

export function voterNames(voters: PollOption["voters"]) {
  const rest = voters.length - shownNames;
  const names = voters.slice(0, shownNames).map((voter) => voter.nickname);
  return names.join(", ") + (rest > 0 ? `, +${rest}` : "");
}

/** Pasted tabs become spaces, because the server accepts only plain lines. */
export function plainLine(text: string) {
  return text.replace(/\r\n|[\p{Cc}\p{Zl}\p{Zp}]/gu, " ").trim();
}

export function hasDuplicate(options: string[]) {
  return new Set(options.map((option) => option.toLowerCase())).size < options.length;
}
