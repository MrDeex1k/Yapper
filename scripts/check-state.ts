export type Problem = { key: string; message: string };
export type CheckState = { problems: Problem[]; sentAt: number };

const DAY = 24 * 60 * 60 * 1000;

export function parseState(text: string): CheckState {
  const state = JSON.parse(text) as { problems?: Problem[]; keys?: string; sentAt: number };
  // Earlier versions stored only the keys, one per line.
  const problems =
    state.problems ??
    (state.keys ?? "")
      .split("\n")
      .filter(Boolean)
      .map((key) => ({ key, message: key }));
  return { problems, sentAt: state.sentAt };
}

/** Reports a change at once and repeats an unresolved problem daily. */
export function nextAlert(
  previous: CheckState,
  found: Problem[],
  skipped: string[],
  now: number,
): { text: string; state: CheckState } | undefined {
  // A skipped check cannot show that its earlier problems are gone.
  const carried = previous.problems.filter(({ key }) =>
    skipped.some((group) => key === group || key.startsWith(group + ":")),
  );
  const problems = [...found, ...carried];
  const unchanged = signature(problems) === signature(previous.problems);
  if (unchanged && (problems.length === 0 || now - previous.sentAt < DAY)) return undefined;
  const lines = [
    ...found.map(({ message }) => "- " + message),
    ...carried.map(({ message }) => "- " + message + " (not rechecked during maintenance)"),
  ];
  return {
    text: lines.length ? " needs attention:\n" + lines.join("\n") : ": all checks pass again.",
    state: { problems, sentAt: now },
  };
}

function signature(problems: Problem[]) {
  return problems
    .map(({ key }) => key)
    .toSorted()
    .join("\n");
}
