type TextPart = { start: number; text: string; href?: string };

const address = /https?:\/\/[^\s<>"]+/gi;

/** Leaves out the punctuation of the sentence around an address, but keeps `/a_(b)` whole. */
function trimAddress(value: string) {
  let end = value.length;
  while (end > 0) {
    const last = value.charAt(end - 1);
    const text = value.slice(0, end);
    const unopened = last === ")" && text.split(")").length > text.split("(").length;
    if (!unopened && !".,;:!?'”’»…]}*".includes(last)) break;
    end -= 1;
  }
  return value.slice(0, end);
}

/** Splits a message into plain text and the web addresses in it. */
export function textParts(body: string): TextPart[] {
  const parts: TextPart[] = [];
  let end = 0;
  for (const match of body.matchAll(address)) {
    const text = trimAddress(match[0]);
    if (!URL.canParse(text)) continue;
    if (match.index > end) parts.push({ start: end, text: body.slice(end, match.index) });
    parts.push({ start: match.index, text, href: text });
    end = match.index + text.length;
  }
  if (end < body.length) parts.push({ start: end, text: body.slice(end) });
  return parts;
}

export function MessageText({ body }: { body: string }) {
  return (
    <p>
      {textParts(body).map(({ start, text, href }) =>
        href ? (
          <a key={start} href={href} target="_blank" rel="noopener noreferrer">
            {text}
          </a>
        ) : (
          text
        ),
      )}
    </p>
  );
}
