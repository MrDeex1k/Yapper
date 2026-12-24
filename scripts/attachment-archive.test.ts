import assert from "node:assert/strict";
import { createHash, randomUUID } from "node:crypto";
import {
  closeSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test, type TestContext } from "node:test";
import {
  attachmentDirectory,
  attachmentList,
  missingFromExport,
  parseFiles,
  pipePrograms,
  shareFiles,
  verifyFiles,
  type ArchivedFile,
} from "./attachment-archive.ts";

function parent(context: TestContext) {
  const directory = mkdtempSync(join(tmpdir(), "yapper-attachments-"));
  context.after(() => rmSync(directory, { recursive: true, force: true }));
  return directory;
}

const described = (content: string): ArchivedFile => ({
  id: randomUUID(),
  size: content.length,
  sha256: createHash("sha256").update(content).digest("hex"),
});

function backup(
  parent: string,
  name: string,
  createdAt: string,
  files: [ArchivedFile, string][],
  project = "yapper",
) {
  const directory = join(parent, name);
  mkdirSync(join(directory, attachmentDirectory), { recursive: true });
  for (const [file, content] of files)
    writeFileSync(join(directory, attachmentDirectory, file.id), content);
  writeFileSync(join(directory, attachmentList), JSON.stringify(files.map(([file]) => file)));
  writeFileSync(join(directory, "manifest.json"), JSON.stringify({ project, createdAt }));
  return directory;
}

test("a backup shares intact files with the newest backup of the project", async (context) => {
  const root = parent(context);
  const [kept, damaged, added] = [described("kept"), described("damaged"), described("added")];
  backup(root, "old", "2026-01-01T00:00:00Z", [[kept, "kept"]]);
  const newest = backup(root, "new", "2026-01-02T00:00:00Z", [
    [kept, "kept"],
    [damaged, "DAMAGED"],
  ]);
  backup(root, "other", "2026-01-03T00:00:00Z", [[added, "added"]], "another");
  mkdirSync(join(root, "interrupted", attachmentDirectory), { recursive: true });
  const destination = join(root, "next");
  mkdirSync(destination);
  assert.deepEqual(await shareFiles(destination, "yapper", [kept, damaged, added]), [
    damaged,
    added,
  ]);
  assert.equal(
    statSync(join(destination, attachmentDirectory, kept.id)).ino,
    statSync(join(newest, attachmentDirectory, kept.id)).ino,
  );
});

test("the first backup copies every file", async (context) => {
  const destination = join(parent(context), "first");
  mkdirSync(destination);
  const files = [described("one")];
  assert.deepEqual(await shareFiles(destination, "yapper", files), files);
});

test("verification finds changed and lost files but accepts recorded gaps", async (context) => {
  const root = parent(context);
  const file = described("content");
  const directory = backup(root, "one", "2026-01-01T00:00:00Z", [[file, "content"]]);
  assert.deepEqual(await verifyFiles(directory), { files: [file], absent: 0 });
  const path = join(directory, attachmentDirectory, file.id);
  writeFileSync(path, "CONTENT");
  await assert.rejects(verifyFiles(directory), /checksum mismatch/);
  rmSync(path);
  await assert.rejects(verifyFiles(directory), /checksum mismatch/);
  writeFileSync(path + ".missing", "");
  assert.deepEqual(await verifyFiles(directory), { files: [file], absent: 1 });
});

test("the file list accepts only plain identifiers", () => {
  const file = described("content");
  assert.deepEqual(parseFiles(JSON.stringify([file])), [file]);
  assert.throws(() => parseFiles(JSON.stringify([{ ...file, id: "../../etc/passwd" }])));
  assert.throws(() => parseFiles("{}"));
});

test("programs are connected and report their own failures", async (context) => {
  const output = join(parent(context), "output");
  const fd = openSync(output, "wx");
  const [first, second] = await pipePrograms(
    { command: "cat", args: [], input: "text" },
    { command: "tr", args: ["a-z", "A-Z"], output: fd },
    "/",
  );
  closeSync(fd);
  assert.deepEqual([first.status, second.status], [0, 0]);
  assert.equal(readFileSync(output, "utf8"), "TEXT");
  const [, failed] = await pipePrograms(
    { command: "cat", args: [], input: "x".repeat(1 << 20) },
    { command: "sh", args: ["-c", "echo reason >&2; exit 3"] },
    "/",
  );
  assert.equal(failed.status, 3);
  assert.match(failed.stderr, /reason/);
  const [, unknown] = await pipePrograms(
    { command: "cat", args: [], input: "text" },
    { command: "yapper-no-such-program", args: [] },
    "/",
  );
  assert.equal(unknown.missingProgram, true);
  assert.notEqual(unknown.status, 0);
});

test("a failed export names the missing files", () => {
  const [first, second] = [randomUUID(), randomUUID()];
  const line = "2026/12/24 12:00:00 WARN the file store lacks some attachments count=";
  assert.equal(missingFromExport("2026/12/24 12:00:00 INFO ready\n"), undefined);
  assert.equal(missingFromExport(line + "1 first=" + first + "\n"), "1 attachment: " + first);
  assert.equal(
    missingFromExport(line + "5 first=" + first + "," + second + "\n"),
    "5 attachments: " + first + ", " + second + " and 3 more",
  );
  // The server of an older release reports only the count.
  assert.equal(missingFromExport(line + "2\n"), "2 attachments");
});
