import assert from "node:assert/strict";
import { globSync, readFileSync } from "node:fs";
import { test } from "node:test";
import openapi from "../packages/api/openapi.json" with { type: "json" };
import { messages } from "../packages/i18n/src/index.ts";

type Texts = Map<string, string>;

const read = (path: string) => readFileSync(path, "utf8");
const QUOTED = String.raw`"((?:\\.|[^"\\])*)"`;

function pairs(source: string, pattern: string): [string, string][] {
  const found = [...source.matchAll(new RegExp(pattern, "g"))];
  assert.ok(found.length > 0, `Nothing matches ${pattern}`);
  return found.map(([, key, text]) => [key!, text!]);
}
function between(source: string, start: string, end: string) {
  const from = source.indexOf(start);
  const to = source.indexOf(end, from);
  assert.ok(from >= 0 && to > from, `Missing ${start}`);
  return source.slice(from, to);
}

const kotlin = read("apps/mobile/shared/src/commonMain/kotlin/yapper/Copy.kt");
const gpui = read("apps/desktop-gpui/src/copy.rs");
const strings = (language: string) =>
  new Map(
    pairs(read(`apps/macos/Yapper/${language}.lproj/Desktop.strings`), `${QUOTED} = ${QUOTED};`),
  );
const mobile = (name: string) =>
  new Map(pairs(between(kotlin, `val ${name} = mapOf(`, "\n)"), `${QUOTED} to ${QUOTED}`));
const desktop = (name: string) =>
  new Map(pairs(between(gpui, `const ${name}: Copy`, "\n};"), String.raw`(\w+):\s*${QUOTED}`));

/** Clients that name their texts. */
const keyed = {
  Web: [new Map(Object.entries(messages.en)), new Map(Object.entries(messages.pl))],
  macOS: [strings("en"), strings("pl")],
  mobile: [mobile("english"), mobile("polish")],
  "Windows and Linux": [desktop("EN"), desktop("PL")],
} satisfies Record<string, [Texts, Texts]>;

test("every text exists in both languages", () => {
  for (const [client, [english, polish]] of Object.entries(keyed))
    assert.deepEqual([...polish.keys()].sort(), [...english.keys()].sort(), client);
});

test("the same English text has one Polish translation in all clients", () => {
  const translations = new Map<string, Map<string, Set<string>>>();
  function add(client: string, english: string, polish: string) {
    const known = translations.get(english) ?? new Map<string, Set<string>>();
    translations.set(english, known.set(polish, (known.get(polish) ?? new Set()).add(client)));
  }
  for (const [client, [english, polish]] of Object.entries(keyed))
    for (const [key, text] of english) add(client, text, polish.get(key) ?? "");
  // Texts next to the code that shows them: text("English", "Polski") and Case => ("English", "Polski").
  const pair = String.raw`(?:\btext|=> )\(\s*${QUOTED},\s*${QUOTED},?\s*\)`;
  for (const [client, files] of [
    ["terminal", globSync("apps/terminal/src/**/*.rs")],
    ["Windows and Linux", ["apps/desktop-gpui/src/copy.rs"]],
  ] as const)
    for (const [english, polish] of pairs(files.map(read).join("\n"), pair))
      add(client, english, polish);

  const differing = [...translations]
    .filter(([, polish]) => polish.size > 1)
    .map(([english, polish]) => [
      english,
      ...[...polish].map(([text, clients]) => `${text} (${[...clients].join(", ")})`),
    ]);
  assert.deepEqual(differing, []);
});

test("macOS and phones explain every server error", () => {
  const codes = openapi.components.schemas.Error.properties.code.enum;
  for (const client of ["macOS", "mobile"] as const)
    assert.deepEqual(
      codes.filter((code) => !keyed[client][0].has(code)),
      [],
      client,
    );
});
