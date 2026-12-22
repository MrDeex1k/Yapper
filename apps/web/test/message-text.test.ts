import { expect, test } from "bun:test";
import { textParts } from "../src/message-text";

const links = (body: string) => textParts(body).flatMap((part) => part.href ?? []);

test("web addresses become links without the punctuation around them", () => {
  const body = "Zobacz (https://example.com/a_(b)), potem HTTP://example.org/?q=1#x.\nKoniec";
  expect(links(body)).toEqual(["https://example.com/a_(b)", "HTTP://example.org/?q=1#x"]);
  expect(
    textParts(body)
      .map((part) => part.text)
      .join(""),
  ).toBe(body);
});

test("only complete http and https addresses are links", () => {
  for (const body of ["javascript:alert(1)", "https://", "ftp://example.com", "example.com", ""])
    expect(links(body)).toEqual([]);
});
