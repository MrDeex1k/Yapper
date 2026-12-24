import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import {
  createReadStream,
  existsSync,
  linkSync,
  lstatSync,
  mkdirSync,
  readFileSync,
  readdirSync,
} from "node:fs";
import { basename, dirname, join } from "node:path";
import type { Readable, Writable } from "node:stream";
import { pipeline } from "node:stream/promises";

export type ArchivedFile = { id: string; size: number; sha256: string };
export const attachmentList = "attachments.json";
export const attachmentDirectory = "attachments";
/** An empty file with this ending stands for one that the store no longer had. */
const missing = ".missing";

export async function checksum(path: string, signal?: AbortSignal) {
  const hash = createHash("sha256");
  for await (const bytes of createReadStream(path, { flags: "r", signal })) hash.update(bytes);
  return hash.digest("hex");
}

export function parseFiles(text: string): ArchivedFile[] {
  const files = JSON.parse(text) as ArchivedFile[];
  if (
    !Array.isArray(files) ||
    files.some(({ id, sha256 }) => !/^[0-9a-f-]{36}$/.test(id) || !/^[0-9a-f]{64}$/.test(sha256))
  )
    throw new Error("The attachment list is invalid");
  return files;
}

async function intact(path: string, file: ArchivedFile, signal?: AbortSignal) {
  const status = lstatSync(path, { throwIfNoEntry: false });
  return (
    status?.isFile() === true &&
    status.size === file.size &&
    (await checksum(path, signal)) === file.sha256
  );
}

/** Finds the files of the newest unencrypted backup next to this one. */
function previousFiles(destination: string, project: string) {
  const parent = dirname(destination);
  let newest: { createdAt: number; path: string } | undefined;
  for (const entry of readdirSync(parent, { withFileTypes: true })) {
    const path = join(parent, entry.name, attachmentDirectory);
    if (!entry.isDirectory() || entry.name === basename(destination) || !existsSync(path)) continue;
    try {
      const manifest = JSON.parse(
        readFileSync(join(parent, entry.name, "manifest.json"), "utf8"),
      ) as { project: string; createdAt: string };
      const createdAt = Date.parse(manifest.createdAt);
      if (manifest.project === project && createdAt > (newest?.createdAt ?? 0))
        newest = { createdAt, path };
    } catch {
      // An interrupted backup has no manifest.
    }
  }
  return newest?.path;
}

/** Shares unchanged files with the previous backup and returns the ones to copy. */
export async function shareFiles(
  destination: string,
  project: string,
  files: ArchivedFile[],
  signal?: AbortSignal,
) {
  const target = join(destination, attachmentDirectory);
  mkdirSync(target, { mode: 0o700 });
  const previous = previousFiles(destination, project);
  if (!previous) return files;
  const remaining: ArchivedFile[] = [];
  for (const file of files) {
    const source = join(previous, file.id);
    try {
      if (!(await intact(source, file, signal))) throw new Error("Not usable");
      linkSync(source, join(target, file.id));
    } catch {
      signal?.throwIfAborted();
      // The file is new, or this file system has no hard links.
      remaining.push(file);
    }
  }
  return remaining;
}

/** Checks every listed file and returns how many the store no longer had. */
export async function verifyFiles(directory: string, signal?: AbortSignal) {
  const files = parseFiles(readFileSync(join(directory, attachmentList), "utf8"));
  let absent = 0;
  for (const file of files) {
    const path = join(directory, attachmentDirectory, file.id);
    if (existsSync(path + missing)) absent++;
    else if (!(await intact(path, file, signal)))
      throw new Error("Archive checksum mismatch for attachment " + file.id);
  }
  return { files, absent };
}

/** Reads which files the server could not export. It names only the first ones. */
export function missingFromExport(stderr: string) {
  const found = /lacks some attachments count=(\d+)(?: first=([0-9a-f,-]+))?/.exec(stderr);
  if (!found) return;
  const count = Number(found[1]);
  const names = found[2]?.split(",") ?? [];
  const more = count - names.length;
  return (
    count +
    (count === 1 ? " attachment" : " attachments") +
    (names.length ? ": " + names.join(", ") + (more > 0 ? " and " + more + " more" : "") : "")
  );
}

export type Step = {
  command: string;
  args: string[];
  env?: NodeJS.ProcessEnv;
  /** Text or an open file to read. */
  input?: string | number;
  /** An open file to write. */
  output?: number;
};
type StepResult = { status: number | null; missingProgram: boolean; stderr: string };
const maxStderr = 64 * 1024;

/** Runs two programs with the output of the first one as the input of the second. */
export async function pipePrograms(
  first: Step,
  second: Step,
  cwd: string,
  signal?: AbortSignal,
): Promise<[StepResult, StepResult]> {
  const start = (step: Step, stdin: "pipe" | number, stdout: "pipe" | "ignore" | number) => {
    const child = spawn(step.command, step.args, {
      cwd,
      env: step.env,
      signal,
      stdio: [stdin, stdout, "pipe"],
    });
    const result: StepResult = { status: null, missingProgram: false, stderr: "" };
    child.stderr!.on("data", (bytes: Buffer) => {
      // The reason for a failure is at the end.
      result.stderr = (result.stderr + bytes.toString("utf8")).slice(-maxStderr);
    });
    const closed = new Promise<StepResult>((done) => {
      child.once("error", (error: NodeJS.ErrnoException) => {
        result.missingProgram = error.code === "ENOENT";
      });
      child.once("close", (status) => {
        result.status = status;
        done(result);
      });
    });
    return { child, closed };
  };
  const consumer = start(second, "pipe", second.output ?? "ignore");
  const producer = start(first, typeof first.input === "number" ? first.input : "pipe", "pipe");
  if (typeof first.input !== "number") {
    producer.child.stdin!.on("error", () => {});
    producer.child.stdin!.end(first.input ?? "");
  }
  // A program that ends early closes its side. Its status tells what went wrong.
  await pipeline(producer.child.stdout as Readable, consumer.child.stdin as Writable).catch(
    () => {},
  );
  const results = await Promise.all([producer.closed, consumer.closed]);
  signal?.throwIfAborted();
  return results;
}
