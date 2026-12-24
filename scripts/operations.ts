import { execFileSync, spawn, spawnSync } from "node:child_process";
import { X509Certificate, createPrivateKey } from "node:crypto";
import {
  closeSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  openSync,
  readFileSync,
  readdirSync,
  rmSync,
  rmdirSync,
  statSync,
  statfsSync,
  writeFileSync,
} from "node:fs";
import { tmpdir } from "node:os";
import { basename, dirname, join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setImmediate } from "node:timers/promises";
import { connect } from "node:tls";
import { parseArgs } from "node:util";
import { fileURLToPath } from "node:url";
import {
  attachmentDirectory,
  attachmentList,
  checksum,
  missingFromExport,
  parseFiles,
  pipePrograms,
  shareFiles,
  verifyFiles,
  type ArchivedFile,
  type Step,
} from "./attachment-archive.ts";
import { installTurnPair } from "./turn-pair.ts";
import { nextAlert, parseState, type CheckState, type Problem } from "./check-state.ts";

const root = fileURLToPath(new URL("..", import.meta.url));
const { values, positionals } = parseArgs({
  allowPositionals: true,
  options: {
    project: { type: "string", default: "yapper" },
    "env-file": { type: "string", default: ".env" },
    smoke: { type: "boolean" },
    turn: { type: "boolean" },
    pqc: { type: "boolean" },
    "internal-tls": { type: "boolean" },
    "external-s3": { type: "boolean" },
    bucket: { type: "string" },
    recipient: { type: "string" },
    identity: { type: "string" },
    "leave-stopped": { type: "boolean" },
    online: { type: "boolean" },
    "allow-missing": { type: "boolean" },
    to: { type: "string" },
    keep: { type: "string", default: "14" },
    "max-backup-age": { type: "string", default: "26" },
  },
});
const [command, archive, output] = positionals;
const project = values.project;
const profiles = [
  ...(values.turn ? ["turn"] : []),
  ...(values.smoke ? ["smoke"] : []),
  ...(values.pqc ? ["pqc"] : []),
  ...(values["internal-tls"] ? ["internal-tls"] : []),
  // It removes a service that the other files extend, so it comes last.
  ...(values["external-s3"] ? ["external-s3"] : []),
];
const profile = profiles.join("+") || "base";
const files = ["compose.yaml", ...profiles.map((name) => "compose." + name + ".yaml")];
const authDatabase = { name: "yapper_auth", password: "AUTH_DB_PASSWORD" };
const appDatabase = { name: "yapper_app", password: "APP_DB_PASSWORD" };
const databases = [authDatabase, appDatabase];
const turnFiles = values.turn ? ["fullchain.pem", "privkey.pem"] : [];
const archiveFiles = [
  ".env",
  "images.json",
  ...files,
  ...turnFiles,
  ...databases.map(({ name }) => name + ".dump"),
  attachmentList,
];
const encryptedAttachments = "attachments.tar.age";
const manifestName = "manifest.json";
const maintenance = [
  "ingress",
  "server",
  "auth",
  "livekit",
  ...(values["internal-tls"] ? ["livekit-tls"] : []),
  ...(values.turn ? ["tls-router"] : []),
];
let envFile = resolve(values["env-file"]);
function deploymentEnvironment(checkout = root) {
  const env = { ...process.env };
  // Compose gives the shell precedence over --env-file. Keep Docker client
  // settings, but resolve deployment values entirely from the selected file.
  const sources = [...files.map((file) => join(checkout, file)), envFile];
  for (const path of sources) {
    const source = readFileSync(path, "utf8");
    for (const [, braced, bare] of source.matchAll(/\$(?:\{([A-Za-z_]\w*)|([A-Za-z_]\w*))/g)) {
      const name = braced ?? bare;
      if (name) delete env[name];
    }
  }
  return env;
}
const composeIn = (checkout: string, ...args: string[]) => [
  "compose",
  "--project-name",
  project,
  "--env-file",
  envFile,
  ...files.flatMap((file) => ["-f", join(checkout, file)]),
  ...args,
];
const compose = (...args: string[]) => composeIn(root, ...args);
const docker = (...args: string[]) =>
  execFileSync("docker", args, {
    cwd: root,
    env: args[0] === "compose" ? deploymentEnvironment() : process.env,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
const git = (...args: string[]) =>
  execFileSync("git", args, {
    cwd: root,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  }).trim();
const services = () =>
  docker(...compose("ps", "--services", "--status", "running"))
    .trim()
    .split(/\s+/);

type Manifest = {
  online?: boolean;
  /** The operator accepted that this coordinated backup lacks files. */
  allowMissing?: boolean;
  format: number;
  project: string;
  profile: string;
  revision: string;
  dirtySource: boolean;
  createdAt: string;
  files: Record<string, string>;
};

type ComposeService = {
  image?: string;
  build?: unknown;
  command?: string[] | null;
  environment?: Record<string, string | null>;
  volumes?: { source: string; target: string }[];
};

// The internal TLS overlay changes PostgreSQL only through its command and mounts.
const postgresTlsTargets = ["/run/yapper-tls/postgres", "/etc/postgresql/yapper-pg-hba.conf"];
const postgresImageCommand = ["postgres"];

async function withInterruption<T>(operation: string, run: (signal: AbortSignal) => Promise<T>) {
  const interruption = new AbortController();
  const interrupt = (signal: NodeJS.Signals) => {
    interruption.abort(new Error(operation + " interrupted by " + signal));
    process.exitCode = signal === "SIGINT" ? 130 : 143;
  };
  process.on("SIGINT", interrupt);
  process.on("SIGTERM", interrupt);
  try {
    // Callers clean up inside run, while the handlers still keep signals from terminating Node.
    return await run(interruption.signal);
  } catch (error) {
    throw interruption.signal.reason ?? error;
  } finally {
    process.off("SIGINT", interrupt);
    process.off("SIGTERM", interrupt);
  }
}

const migrationServices = ["auth-migrate", "server-migrate"];
function checkMigrations() {
  for (const service of migrationServices) {
    const ids = docker(
      "ps",
      "--quiet",
      "--filter",
      "label=com.docker.compose.project=" + project,
      "--filter",
      "label=com.docker.compose.service=" + service,
    );
    if (ids.trim()) throw new Error("Wait for the running " + service + " before maintenance");
  }
}

function sourceConfiguration() {
  const model = JSON.parse(docker(...compose("config", "--format", "json"))) as {
    services: Record<string, ComposeService>;
  };
  const containers = docker(
    "ps",
    "--all",
    "--quiet",
    "--filter",
    "label=com.docker.compose.project=" + project,
  )
    .trim()
    .split(/\s+/)
    .filter(Boolean);
  if (containers.length === 0) throw new Error("The backup project has no containers");
  const installed = JSON.parse(docker("inspect", ...containers)) as {
    Config: { Cmd: string[] | null; Env: string[]; Image: string; Labels: Record<string, string> };
    Mounts: { Source: string; Destination: string }[];
  }[];
  for (const { Config: config, Mounts } of installed) {
    if (config.Labels["com.docker.compose.oneoff"] === "True") continue;
    const service = config.Labels["com.docker.compose.service"];
    if (!service)
      throw new Error("The backup project contains a container without a service label");
    const expected = model.services[service];
    if (!expected)
      throw new Error("The selected profile omits the installed " + service + " service");
    if (expected.image && config.Image !== expected.image) {
      throw new Error("The installed " + service + " image differs from the archive configuration");
    }
    if (service === "ingress") {
      const pqcTarget = "/etc/caddy/site.d/pqc.caddyfile";
      const expectedPath = expected.volumes?.find(({ target }) => target === pqcTarget)?.source;
      const mount = Mounts.find(({ Destination }) => Destination === pqcTarget);
      if (values.pqc) {
        if (!expectedPath || mount?.Source !== expectedPath) {
          throw new Error(
            "The installed ingress PQC configuration differs from the selected profile",
          );
        }
      } else if (mount) {
        throw new Error("The selected profile omits the installed ingress PQC configuration");
      }
    }
    if (service === "postgres") {
      for (const target of postgresTlsTargets) {
        const expectedPath = expected.volumes?.find((volume) => volume.target === target)?.source;
        const mount = Mounts.find(({ Destination }) => Destination === target);
        if (expectedPath ? mount?.Source !== expectedPath : mount) {
          throw new Error(
            "The installed PostgreSQL TLS configuration differs from the selected profile",
          );
        }
      }
      const expectedCommand = expected.command ?? postgresImageCommand;
      if (JSON.stringify(config.Cmd ?? []) !== JSON.stringify(expectedCommand)) {
        throw new Error("The installed PostgreSQL command differs from the selected profile");
      }
    }
    if (service === "livekit" && values.turn) {
      const expectedPath = expected.volumes?.find(({ target }) => target === "/turn-certs")?.source;
      const mount = Mounts.find(({ Destination }) => Destination === "/turn-certs");
      if (!expectedPath || mount?.Source !== expectedPath) {
        throw new Error(
          "The installed TURN certificate mount differs from the archive configuration",
        );
      }
    }
    const actual = new Map(
      config.Env.map((entry) => {
        const index = entry.indexOf("=");
        return [entry.slice(0, index), entry.slice(index + 1)];
      }),
    );
    for (const [key, value] of Object.entries(expected.environment ?? {})) {
      if (value !== null && actual.get(key) !== value) {
        throw new Error(
          "The installed " +
            service +
            " service differs from the archive environment (" +
            key +
            ")",
        );
      }
    }
  }
  return model;
}

async function verify(directory: string, signal?: AbortSignal) {
  const manifest = JSON.parse(readFileSync(join(directory, manifestName), "utf8")) as Manifest;
  if (
    manifest.format !== 2 ||
    manifest.profile !== profile ||
    !/^[0-9a-f]{40}$/.test(manifest.revision) ||
    !Number.isFinite(Date.parse(manifest.createdAt))
  ) {
    throw new Error("Archive format, revision, or Compose profile is invalid");
  }
  for (const name of archiveFiles) {
    if ((await checksum(join(directory, name), signal)) !== manifest.files[name]) {
      throw new Error("Archive checksum mismatch for " + name);
    }
  }
  const attachments = await verifyFiles(directory, signal);
  if (attachments.absent && manifest.online === false && !manifest.allowMissing)
    throw new Error("Coordinated backup has missing attachments");
  return { ...manifest, attachments };
}

const MAX_AGE_STDERR_BYTES = 4096;

function classifyAgeFailure(
  mode: "encrypt" | "decrypt",
  stderr: string,
  entryName?: string,
): string {
  const action = mode === "encrypt" ? "encryption" : "decryption";
  const suffix = entryName ? " (" + basename(entryName) + ")" : "";
  if (mode === "decrypt" && /no identity matched/i.test(stderr)) {
    return "age decryption failed: identity does not match backup recipient" + suffix;
  }
  if (
    mode === "decrypt" &&
    /failed to parse|unknown identity|no identities found|passphrase/i.test(stderr)
  ) {
    return "age decryption failed: identity file is invalid or unsupported" + suffix;
  }
  if (mode === "encrypt" && /malformed recipient|unknown recipient|bech32/i.test(stderr)) {
    return (
      "age encryption failed: recipient is invalid or unsupported by this age version" + suffix
    );
  }
  if (
    mode === "decrypt" &&
    /decrypt and authenticate|header mac|invalid header|not an age file|unexpected eof|truncated/i.test(
      stderr,
    )
  ) {
    return "age decryption failed: ciphertext is damaged or not a valid age file" + suffix;
  }
  if (mode === "decrypt" && /failed to open identity/i.test(stderr)) {
    return "age decryption failed: identity file not found or unreadable" + suffix;
  }
  if (/permission denied/i.test(stderr)) {
    return "age " + action + " failed: permission denied" + suffix;
  }
  if (/no such file|failed to open/i.test(stderr)) {
    return "age " + action + " failed: input file not found or unreadable" + suffix;
  }
  return "age " + action + " failed" + suffix;
}

async function ageFile(
  mode: "encrypt" | "decrypt",
  args: string[],
  output: string,
  entryName: string,
  signal?: AbortSignal,
) {
  const fd = openSync(output, "wx", 0o600);
  try {
    await new Promise<void>((done, fail) => {
      const child = spawn("age", args, { stdio: ["ignore", fd, "pipe"], signal });
      let spawnErrorCode: string | undefined;
      let failedToRun = false;
      const chunks: Buffer[] = [];
      let capturedBytes = 0;
      child.stderr?.on("data", (chunk: Buffer) => {
        if (capturedBytes >= MAX_AGE_STDERR_BYTES) return;
        const remaining = MAX_AGE_STDERR_BYTES - capturedBytes;
        const slice = chunk.length > remaining ? chunk.subarray(0, remaining) : chunk;
        chunks.push(slice);
        capturedBytes += slice.length;
      });
      child.once("error", (error: NodeJS.ErrnoException) => {
        failedToRun = true;
        spawnErrorCode = error.code;
      });
      child.once("close", (status) => {
        if (status === 0) {
          done();
        } else if (failedToRun) {
          fail(
            new Error(
              spawnErrorCode === "ENOENT"
                ? "Could not run age: binary not found"
                : "Could not run age",
            ),
          );
        } else {
          const stderr = Buffer.concat(chunks).toString("utf8");
          fail(new Error(classifyAgeFailure(mode, stderr, entryName)));
        }
      });
    });
  } finally {
    closeSync(fd);
  }
}

async function unseal(directory: string, destination: string, identity: string) {
  mkdirSync(destination, { mode: 0o700 });
  await withInterruption("Unsealing", async (signal) => {
    let complete = false;
    try {
      for (const name of [...archiveFiles, manifestName]) {
        await ageFile(
          "decrypt",
          ["--decrypt", "--identity", identity, join(directory, name + ".age")],
          join(destination, name),
          name,
          signal,
        );
      }
      mkdirSync(join(destination, attachmentDirectory), { mode: 0o700 });
      const [age, tar] = await pipePrograms(
        {
          command: "age",
          args: ["--decrypt", "--identity", identity, join(directory, encryptedAttachments)],
        },
        extractFiles(destination),
        root,
        signal,
      );
      if (age.status !== 0)
        throw new Error(classifyAgeFailure("decrypt", age.stderr, encryptedAttachments));
      if (tar.status !== 0) throw new Error("The attachments could not be unpacked");
      await verify(destination, signal);
      signal.throwIfAborted();
      complete = true;
    } finally {
      // ageFile settles only after age closes, so no child still writes plaintext here.
      if (!complete) rmSync(destination, { recursive: true, force: true });
    }
  });
}

function databaseCommand(database: (typeof databases)[number], program: string, args: string[]) {
  return compose(
    "exec",
    "-T",
    "postgres",
    "sh",
    "-ec",
    'export PGPASSWORD="$' + database.password + '"; exec "$@"',
    "database",
    program,
    "-h",
    values["internal-tls"] ? "/var/run/postgresql" : "127.0.0.1",
    "-U",
    database.name,
    ...args,
  );
}

function transferDatabase(
  directory: string,
  database: (typeof databases)[number],
  mode: "dump" | "list" | "restore",
  snapshot?: string,
) {
  const path = join(directory, database.name + ".dump");
  const output = mode === "dump";
  const fd = output ? openSync(path, "wx", 0o600) : openSync(path, "r");
  const [program, ...args] =
    mode === "dump"
      ? [
          "pg_dump",
          "--format=custom",
          "--no-owner",
          "--no-privileges",
          ...(snapshot ? ["--snapshot", snapshot] : []),
          database.name,
        ]
      : mode === "list"
        ? ["pg_restore", "--list"]
        : [
            "pg_restore",
            "--exit-on-error",
            "--single-transaction",
            "--no-owner",
            "--no-privileges",
            "-d",
            database.name,
          ];
  try {
    const result = spawnSync("docker", databaseCommand(database, program, args), {
      cwd: root,
      env: deploymentEnvironment(),
      stdio: output ? ["ignore", fd, "pipe"] : [fd, "ignore", "pipe"],
    });
    if (result.status !== 0) throw new Error(mode + " failed for " + database.name);
  } finally {
    closeSync(fd);
  }
}

/** Keep the exporting transaction open until pg_dump has used its snapshot. */
async function dumpApplication(directory: string, signal: AbortSignal) {
  const command = databaseCommand(appDatabase, "psql", [
    "-XqAt",
    "-v",
    "ON_ERROR_STOP=1",
    "-d",
    appDatabase.name,
  ]);
  const session = spawn("docker", command, {
    cwd: root,
    env: deploymentEnvironment(),
    stdio: ["pipe", "pipe", "ignore"],
    signal,
  });
  const closed = new Promise<number | null>((resolve) => {
    session.once("error", () => resolve(null));
    session.once("close", resolve);
  });
  session.stdin.on("error", () => {});
  const lines = createInterface({ input: session.stdout });
  let snapshot = "";
  const files: ArchivedFile[] = [];
  try {
    session.stdin.write(`BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY;
      SELECT pg_export_snapshot();
      SELECT json_build_object('id',id,'size',size,'sha256',encode(sha256,'hex'))
        FROM attachments WHERE uploaded_at IS NOT NULL AND deleted_at IS NULL ORDER BY id;
      SELECT 'ready';
`);
    for await (const line of lines) {
      if (!snapshot) {
        if (!/^[0-9a-f-]+$/i.test(line)) throw new Error("Invalid database snapshot");
        snapshot = line;
      } else if (line === "ready") {
        signal.throwIfAborted();
        transferDatabase(directory, appDatabase, "dump", snapshot);
        session.stdin.end("COMMIT;\n");
        if ((await closed) !== 0) throw new Error("Database snapshot session failed");
        return files;
      } else {
        files.push(...parseFiles("[" + line + "]"));
      }
    }
    throw new Error("Could not read the attachment snapshot");
  } finally {
    lines.close();
    if (!session.stdin.writableEnded) session.stdin.end();
    session.stdout.resume();
    await closed;
  }
}

const extractFiles = (directory: string): Step => ({
  command: "tar",
  args: ["-x", "-o", "-f", "-", "-C", join(directory, attachmentDirectory)],
});

/** Runs an attachment command of the server in a container of its own. */
function attachmentCommand(command: "list" | "export" | "import", image?: string): Step {
  return {
    command: "docker",
    args: compose(
      "-f",
      join(root, "deploy/compose.attachments.yaml"),
      "--progress",
      "quiet",
      "run",
      "--rm",
      "--no-deps",
      "-T",
      ...(values.bucket ? ["-e", "S3_BUCKET=" + values.bucket] : []),
      "server",
      "attachments",
      command,
    ),
    env: { ...deploymentEnvironment(), ...(image ? { YAPPER_SERVER_IMAGE: image } : {}) },
  };
}

// Compose can print configuration values, so only the server's own message is shown.
function attachmentFailure(command: string, stderr: string) {
  const reason = /ERROR server stopped error=(.*)/.exec(stderr)?.[1];
  return new Error("Attachment " + command + " failed" + (reason ? ": " + reason : ""));
}

/** Copies the files that the dumped database refers to while the file store runs. */
async function backupAttachments(
  directory: string,
  destination: string,
  files: ArchivedFile[],
  acceptMissing: boolean,
  recipient: string | undefined,
  signal: AbortSignal,
) {
  // A new release may have been built under the same image name already.
  const container = docker(...compose("ps", "--quiet", "--all", "server")).trim();
  if (!container) throw new Error("The server service has no container");
  const image = docker("inspect", "--format", "{{.Image}}", container).trim();
  writeFileSync(join(directory, attachmentList), JSON.stringify(files) + "\n", { mode: 0o600 });
  const wanted: ArchivedFile[] = recipient
    ? files
    : await shareFiles(directory, project, files, signal);
  if (!recipient && wanted.length === 0) return;
  const source = { ...attachmentCommand("export", image), input: JSON.stringify(wanted) };
  const fd = recipient ? openSync(join(destination, encryptedAttachments), "wx", 0o600) : undefined;
  try {
    const [server, target] = await pipePrograms(
      source,
      recipient
        ? { command: "age", args: ["--encrypt", "--recipient", recipient], output: fd }
        : extractFiles(directory),
      root,
      signal,
    );
    if (recipient && target.status !== 0)
      throw new Error(classifyAgeFailure("encrypt", target.stderr, encryptedAttachments));
    if (target.status !== 0) throw new Error("The attachments could not be written");
    if (server.status !== 0) throw attachmentFailure("export", server.stderr);
    const absent = missingFromExport(server.stderr);
    if (absent && !acceptMissing)
      throw new Error(
        "The file store lacks " +
          absent +
          "\nRestore the objects, delete their messages, or accept the gaps with --allow-missing." +
          "\nSee Attachments in a backup in docs/operations.md.",
      );
    if (absent) console.warn("The backup records that the file store lacks " + absent);
  } finally {
    if (fd !== undefined) closeSync(fd);
  }
}

type BackupMode = "resume" | "leave-stopped" | "online";

async function backup(destination: string, recipient?: string, mode: BackupMode = "resume") {
  if (recipient) {
    const probe = spawnSync("age", ["--encrypt", "--recipient", recipient], {
      input: "",
      stdio: ["pipe", "ignore", "pipe"],
      maxBuffer: MAX_AGE_STDERR_BYTES,
    });
    if (probe.error) {
      throw new Error(
        (probe.error as NodeJS.ErrnoException).code === "ENOENT"
          ? "Could not run age: binary not found"
          : "Could not run age",
      );
    }
    if (probe.status !== 0) {
      const stderr =
        typeof probe.stderr === "string"
          ? probe.stderr
          : probe.stderr
            ? probe.stderr.subarray(0, MAX_AGE_STDERR_BYTES).toString("utf8")
            : "";
      throw new Error(classifyAgeFailure("encrypt", stderr));
    }
  }
  checkMigrations();
  const running = services();
  const paused =
    mode === "online" ? [] : maintenance.filter((service) => running.includes(service));
  if (!running.includes("postgres")) throw new Error("PostgreSQL is not running");
  if (!values["external-s3"] && !running.includes("rustfs"))
    throw new Error("The file store is not running");
  const environment = readFileSync(envFile);
  const config = sourceConfiguration();
  if (!environment.equals(readFileSync(envFile)))
    throw new Error("The environment file changed during backup validation");
  mkdirSync(destination, { mode: 0o700 });
  await withInterruption("Backup", async (signal) => {
    let needsResume = paused.length > 0;
    let complete = false;
    let directory = destination;
    try {
      if (recipient) directory = mkdtempSync(join(dirname(destination), ".yapper-backup-"));
      if (needsResume) docker(...compose("stop", ...paused));
      await setImmediate(undefined, { signal });
      checkMigrations();
      const manifest: Manifest = {
        online: mode === "online",
        ...(values["allow-missing"] && { allowMissing: true }),
        format: 2,
        project,
        profile,
        createdAt: new Date().toISOString(),
        dirtySource: Boolean(
          execFileSync("git", ["status", "--porcelain"], {
            cwd: root,
            encoding: "utf8",
          }).trim(),
        ),
        revision: execFileSync("git", ["rev-parse", "HEAD"], {
          cwd: root,
          encoding: "utf8",
        }).trim(),
        files: {},
      };
      writeFileSync(join(directory, ".env"), environment, { mode: 0o600 });
      writeFileSync(
        join(directory, "images.json"),
        docker(...compose("images", "--format", "json")),
        { mode: 0o600 },
      );
      for (const name of files) {
        writeFileSync(join(directory, name), readFileSync(join(root, name)), {
          mode: 0o600,
        });
      }
      if (turnFiles.length > 0) {
        const mount = config.services.livekit?.volumes?.find(
          ({ target }) => target === "/turn-certs",
        );
        if (!mount) throw new Error("TURN certificate mount is missing");
        for (const name of turnFiles) {
          writeFileSync(join(directory, name), readFileSync(join(mount.source, name)), {
            mode: 0o600,
          });
        }
      }
      // The application refers to accounts, so its dump comes first. An account created between
      // the two dumps is then only unused, never missing.
      const attachments = await dumpApplication(directory, signal);
      transferDatabase(directory, appDatabase, "list");
      await setImmediate(undefined, { signal });
      transferDatabase(directory, authDatabase, "dump");
      transferDatabase(directory, authDatabase, "list");
      await setImmediate(undefined, { signal });
      // While the application is stopped, nobody can delete a file that the dump refers to.
      await backupAttachments(
        directory,
        destination,
        attachments,
        mode === "online" || values["allow-missing"] === true,
        recipient,
        signal,
      );
      if (needsResume && mode === "resume") {
        docker(...compose("start", ...paused));
        needsResume = false;
      }
      for (const name of archiveFiles) {
        manifest.files[name] = await checksum(join(directory, name), signal);
      }
      if (
        !recipient &&
        (await verifyFiles(directory, signal)).absent &&
        !manifest.online &&
        !manifest.allowMissing
      )
        throw new Error("Coordinated backup has missing attachments");
      writeFileSync(join(directory, manifestName), JSON.stringify(manifest, null, 2) + "\n", {
        mode: 0o600,
      });
      if (recipient) {
        for (const name of [...archiveFiles, manifestName]) {
          await ageFile(
            "encrypt",
            ["--encrypt", "--recipient", recipient, join(directory, name)],
            join(destination, name + ".age"),
            name,
            signal,
          );
        }
      }
      signal.throwIfAborted();
      complete = true;
    } finally {
      try {
        if (needsResume && !complete) docker(...compose("start", ...paused));
      } finally {
        if (directory !== destination) rmSync(directory, { recursive: true, force: true });
        if (recipient && !complete) rmSync(destination, { recursive: true, force: true });
      }
    }
  });
  console.info(
    (mode === "online"
      ? "Verified online backup written to "
      : "Verified coordinated backup written to ") + destination,
  );
}

async function restore(directory: string) {
  const manifest = await verify(directory);
  if (manifest.project === project) throw new Error("Restore into a different Compose project");
  for (const name of files) {
    if ((await checksum(join(root, name))) !== manifest.files[name]) {
      throw new Error("Check out the archived Compose configuration before restoring");
    }
  }
  envFile = join(directory, ".env");
  if (
    docker(...compose("ps", "--all", "--quiet")).trim() ||
    docker(
      "volume",
      "ls",
      "--quiet",
      "--filter",
      "label=com.docker.compose.project=" + project,
    ).trim()
  ) {
    throw new Error("Restore project already has containers or volumes");
  }
  docker(
    ...compose("up", "-d", "--wait", "postgres", ...(values["external-s3"] ? [] : ["rustfs"])),
  );
  for (const database of databases) transferDatabase(directory, database, "list");
  for (const database of databases) transferDatabase(directory, database, "restore");
  {
    const [tar, server] = await pipePrograms(
      {
        command: "tar",
        args: ["-c", "-f", "-", "-C", join(directory, attachmentDirectory), "."],
        env: { ...process.env, COPYFILE_DISABLE: "1" },
      },
      attachmentCommand("import"),
      root,
    );
    if (server.status !== 0) throw attachmentFailure("import", server.stderr);
    if (tar.status !== 0) throw new Error("The attachments could not be read");
    const counts = /attachments imported count=(\d+) missing=(\d+)/.exec(server.stderr);
    if (!counts) throw new Error("Attachment import did not report its result");
    console.info("Imported " + counts[1] + " attachments. Missing " + counts[2] + ".");
    if (Number(counts[2]) !== manifest.attachments.absent)
      throw new Error("Missing attachments differ from the verified archive");
  }
  console.info(
    "Restored both databases. Start the verified image revision with the archived environment.",
  );
}

const postgresMajor = (model: { services: Record<string, ComposeService> }) =>
  /:(\d+)/.exec(model.services.postgres?.image ?? "")?.[1];

/** Replaces the running release with another source revision after a verified backup. */
async function update(destination: string, target: string) {
  const previous = git("rev-parse", "HEAD");
  let next: string;
  try {
    next = git("rev-parse", "--verify", "--end-of-options", target + "^{commit}");
  } catch {
    throw new Error("The source revision was not found. Fetch it first");
  }
  if (next === previous) throw new Error("The checkout already uses this revision");
  if (git("status", "--porcelain", "--untracked-files=no"))
    throw new Error("Commit or remove the source changes before an update");
  if (git("rev-list", "--count", next + ".." + previous) !== "0")
    throw new Error("The new revision does not contain the installed one");
  if (existsSync(destination)) throw new Error("Provide a new backup directory");
  const installed = sourceConfiguration();

  await withInterruption("Update", async (signal) => {
    const parent = mkdtempSync(join(tmpdir(), "yapper-update-"));
    const checkout = join(parent, "source");
    try {
      git("worktree", "add", "--detach", checkout, next);
      const env = deploymentEnvironment(checkout);
      const read = spawnSync("docker", composeIn(checkout, "config", "--format", "json"), {
        cwd: checkout,
        env,
        encoding: "utf8",
      });
      if (read.status !== 0)
        throw new Error(
          "The new release rejects the environment file. Compare it with the new .env.example",
        );
      const model = JSON.parse(read.stdout) as { services: Record<string, ComposeService> };
      if (postgresMajor(model) !== postgresMajor(installed))
        throw new Error(
          "The new release needs another PostgreSQL major version. Move the data by dump",
        );
      // The build can take over an image name, so the running images get names of their own.
      for (const [service, { image, build }] of Object.entries(installed.services)) {
        if (!image || !build || migrationServices.includes(service)) continue;
        const id = docker(...compose("ps", "--quiet", "--all", service)).trim();
        if (!id) throw new Error("The " + service + " service has no container");
        docker(
          "tag",
          docker("inspect", "--format", "{{.Image}}", id).trim(),
          rollbackImage(service, previous),
        );
      }
      console.info("Building the new release. The current one keeps running.");
      const build = spawnSync("docker", composeIn(checkout, "build"), {
        cwd: checkout,
        env,
        stdio: ["ignore", "inherit", "inherit"],
      });
      signal.throwIfAborted();
      if (build.status !== 0)
        throw new Error("The new release could not be built. The current one keeps running");
    } finally {
      rmSync(parent, { recursive: true, force: true });
      git("worktree", "prune");
    }
  });

  console.info("Stopping the application for the backup.");
  const running = services();
  const paused = maintenance.filter((service) => running.includes(service));
  await backup(destination, values.recipient, "leave-stopped");

  await withInterruption("Update", async (signal) => {
    try {
      git("checkout", "--detach", next);
    } catch {
      if (paused.length) docker(...compose("start", ...paused));
      const resumed = services();
      if (paused.some((service) => !resumed.includes(service)))
        throw new Error("Git checkout failed and some services did not resume. Check Compose.");
      throw new Error(
        "Git could not switch to the new revision, so the installed release was started again",
      );
    }
    try {
      console.info("Migrating the databases and starting the new release.");
      docker(...compose("up", "-d", "--no-build", "--remove-orphans", "--wait"));
      signal.throwIfAborted();
      const problems = serviceProblems();
      if (problems.length > 0) throw new Error(problems.map(({ message }) => message).join(". "));
    } catch {
      // Traffic must not reach a release that did not start completely.
      let stopped = false;
      try {
        docker(...compose("stop", ...maintenance));
        stopped = !services().some((service) => maintenance.includes(service));
      } catch {
        // Keep the recovery details even when Docker itself is unavailable.
      }
      throw new Error(
        [
          stopped
            ? "The update failed and the application is stopped."
            : "The update failed. Verify and stop all application services before restoring.",
          "Backup: " + destination,
          "Previous revision: " + previous,
          "Previous images: " + rollbackImage("<service>", previous),
          "Follow the rollback steps in docs/operations.md.",
        ].join("\n"),
      );
    }
  });
  console.info("Updated from " + previous + " to " + next + ".");
}

const rollbackImage = (service: string, revision: string) =>
  project + "-" + service + ":before-update-" + revision.slice(0, 12);

/** Hands the certificate that Caddy renews for the TURN hostname over to LiveKit. */
async function renewTurnCertificate() {
  const model = JSON.parse(docker(...compose("config", "--format", "json"))) as {
    services: Record<string, ComposeService>;
  };
  const domain = model.services.ingress?.environment?.YAPPER_TURN_DOMAIN;
  const directory = model.services.livekit?.volumes?.find(
    ({ target }) => target === "/turn-certs",
  )?.source;
  if (!domain || !directory)
    throw new Error("The TURN hostname or certificate directory is missing");
  let pem: string;
  try {
    pem = docker(
      ...compose(
        "exec",
        "-T",
        "ingress",
        "sh",
        "-c",
        'crt=$(ls -t /data/caddy/certificates/*/"$1"/"$1".crt | head -n 1) && cat "$crt" "${crt%.crt}.key"',
        "sh",
        domain,
      ),
    );
  } catch {
    throw new Error("Caddy has no certificate for the TURN hostname yet. Check the ingress log");
  }
  const split = pem.search(/-----BEGIN [A-Z ]*PRIVATE KEY-----/);
  if (split < 0) throw new Error("Caddy returned no private key for the TURN hostname");
  const [chain, key] = [pem.slice(0, split), pem.slice(split)];
  const certificate = new X509Certificate(chain);
  if (
    !certificate.checkHost(domain) ||
    !certificate.checkPrivateKey(createPrivateKey(key)) ||
    Date.parse(certificate.validTo) <= Date.now()
  )
    throw new Error("The certificate from Caddy does not fit the TURN hostname");
  const chainPath = join(directory, "fullchain.pem");
  const keyPath = join(directory, "privkey.pem");
  const pending = join(directory, ".restart-required");
  const running = services().includes("livekit");
  let installed: X509Certificate | undefined;
  try {
    const current = new X509Certificate(readFileSync(chainPath));
    if (
      current.checkHost(domain) &&
      current.checkPrivateKey(createPrivateKey(readFileSync(keyPath))) &&
      Date.parse(current.validTo) >= Date.parse(certificate.validTo)
    )
      installed = current;
  } catch {
    // Bootstrap or repair an interrupted replacement with the verified pair.
  }
  if (!installed) {
    if (running) writeFileSync(pending, "", { mode: 0o600 });
    installTurnPair(directory, chain, key);
    installed = certificate;
  }
  if (!running) {
    console.info("TURN files installed. Start LiveKit to use them.");
    return;
  }
  const expected = installed.fingerprint256;
  const active = async () => (await publicCertificate(domain)).fingerprint === expected;
  // A failed probe alone must not interrupt calls when the files have not changed.
  const matches = await active().catch((error: unknown) => {
    if (!existsSync(pending)) throw error;
    return false;
  });
  if (!matches) {
    writeFileSync(pending, "", { mode: 0o600 });
    docker(...compose("restart", "livekit"));
    for (let attempt = 0; attempt < 15; attempt++) {
      await new Promise((done) => setTimeout(done, 1000));
      if (await active().catch(() => false)) break;
      if (attempt === 14) throw new Error("LiveKit did not serve the installed TURN certificate");
    }
  }
  rmSync(pending, { force: true });
  console.info("Verified the active TURN certificate valid until " + installed.validTo + ".");
}

function recoverOwner() {
  checkMigrations();
  if (services().some((service) => maintenance.includes(service))) {
    throw new Error("Stop the application, ingress and media services before recovering the owner");
  }
  if (process.stdin.isTTY) throw new Error("Provide the password from a private file on stdin");
  const result = spawnSync(
    "docker",
    compose("run", "--rm", "--no-deps", "-T", "auth", "bun", "src/operator.ts"),
    {
      cwd: root,
      env: deploymentEnvironment(),
      stdio: "inherit",
    },
  );
  if (result.status !== 0) throw new Error("Owner recovery failed");
}

// Only directories that this command names itself are candidates for removal.
const scheduledName = new RegExp(
  "^" + project + "-(\\d{4})(\\d{2})(\\d{2})T(\\d{2})(\\d{2})(\\d{2})Z$",
);
function scheduledBackups(directory: string) {
  return readdirSync(directory, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && scheduledName.test(entry.name))
    .map(({ name }) => ({ name, path: join(directory, name) }))
    .filter(
      ({ path }) =>
        existsSync(join(path, manifestName)) || existsSync(join(path, manifestName + ".age")),
    )
    .map(({ name, path }) => ({
      path,
      createdAt: Date.parse(name.replace(scheduledName, "$1-$2-$3T$4:$5:$6Z")),
    }))
    .toSorted((a, b) => b.createdAt - a.createdAt);
}

async function scheduledBackup(directory: string, keep: number, recipient?: string) {
  if (!existsSync(directory)) throw new Error("The backup directory does not exist");
  const stamp = new Date().toISOString().replace(/[-:]|\.\d+/g, "");
  const destination = join(directory, project + "-" + stamp);
  if (existsSync(destination)) throw new Error("A backup with this timestamp already exists");
  try {
    await backup(destination, recipient, values.online ? "online" : "resume");
  } catch (error) {
    // A partial copy would keep dumps and credentials that nothing removes later.
    rmSync(destination, { recursive: true, force: true });
    throw error;
  }
  // Old copies go only after the new one is complete.
  const expired = scheduledBackups(directory).slice(keep);
  for (const { path } of expired) rmSync(path, { recursive: true, force: true });
  if (expired.length > 0) console.info("Removed " + expired.length + " expired backups");
}

const DAY = 24 * 60 * 60 * 1000;
const CERTIFICATE_WARNING_DAYS = 14;
const MIN_FREE_FRACTION = 0.1;
const MIN_FREE_BYTES = 2 * 1024 ** 3;
// A large disk has room left for backups and images even below the fraction.
const AMPLE_FREE_BYTES = 20 * 1024 ** 3;

function publicCertificate(domain: string) {
  return new Promise<{ expiry: number; fingerprint: string }>((done, fail) => {
    // The expiry matters here. An untrusted certificate still reports one.
    const socket = connect(
      { host: "127.0.0.1", port: 443, servername: domain, rejectUnauthorized: false },
      () => {
        const peer = socket.getPeerCertificate();
        socket.destroy();
        if (!peer?.fingerprint256) fail(new Error("Missing peer certificate"));
        else done({ expiry: Date.parse(peer.valid_to), fingerprint: peer.fingerprint256 });
      },
    );
    socket.setTimeout(5000, () => socket.destroy(new Error("Timed out")));
    socket.once("error", fail);
  });
}

function serviceProblems(): Problem[] {
  const expected = docker(...compose("config", "--services"))
    .trim()
    .split(/\s+/)
    .filter((service) => !migrationServices.includes(service));
  const { inventory, checks } = collectDiagnostics();
  const problems = expected.flatMap((service): Problem[] => {
    const container = inventory.find((row) => row.service === service);
    if (container?.state !== "running")
      return [{ key: "service:" + service, message: "The " + service + " service is not running" }];
    return container.health === "unhealthy"
      ? [{ key: "service:" + service, message: "The " + service + " service is unhealthy" }]
      : [];
  });
  if (checks?.application?.storage === false)
    problems.push({
      key: "storage",
      message: "The file store is unavailable. Attachments do not work",
    });
  // Running containers can still fail to reach each other.
  if (problems.every(({ key }) => key === "storage") && checks?.application?.ready !== true) {
    const failed = ["database", "auth", "media"].filter(
      (name) => checks?.application?.[name] === false,
    );
    problems.push({
      key: "readiness",
      message: "The application is not ready" + (failed.length ? ": " + failed.join(", ") : ""),
    });
  }
  return problems;
}

async function certificateProblems(): Promise<Problem[]> {
  const model = JSON.parse(docker(...compose("config", "--format", "json"))) as {
    services: Record<string, ComposeService>;
  };
  const sources: { name: string; expiry: () => number | Promise<number> }[] = [];
  const domain = model.services.ingress?.environment?.YAPPER_DOMAIN;
  if (!values.smoke && domain)
    sources.push({ name: "public", expiry: async () => (await publicCertificate(domain)).expiry });
  const file = (name: string, path: string) =>
    sources.push({
      name,
      expiry: () => Date.parse(new X509Certificate(readFileSync(path)).validTo),
    });
  for (const [service, { volumes }] of Object.entries(model.services)) {
    for (const { source, target } of volumes ?? []) {
      if (target === "/turn-certs") {
        const turn = model.services.ingress?.environment?.YAPPER_TURN_DOMAIN;
        if (turn)
          sources.push({
            name: "TURN",
            expiry: async () => (await publicCertificate(turn)).expiry,
          });
        else file("TURN", join(source, "fullchain.pem"));
      }
      if (target === "/run/yapper-tls/" + service.replace(/-tls$/, ""))
        file(
          "internal " + service,
          join(source, service === "rustfs" ? "rustfs_cert.pem" : "tls.crt"),
        );
      if (target === "/run/yapper-tls/ca.crt" && service === "server") file("internal CA", source);
    }
  }
  const problems: Problem[] = [];
  for (const { name, expiry } of sources) {
    const key = "certificate:" + name;
    try {
      const days = Math.floor(((await expiry()) - Date.now()) / DAY);
      if (Number.isNaN(days)) throw new Error("No expiry date");
      if (days < CERTIFICATE_WARNING_DAYS)
        problems.push({
          key,
          message:
            "The " +
            name +
            " certificate " +
            (days < 0 ? "expired" : "expires in " + days + " days"),
        });
    } catch {
      problems.push({ key, message: "The " + name + " certificate could not be checked" });
    }
  }
  return problems;
}

function diskProblems(backups?: string): Problem[] {
  const dockerRoot = docker("info", "--format", "{{.DockerRootDir}}").trim();
  const paths = new Set([
    existsSync(dockerRoot) ? dockerRoot : root,
    ...(backups ? [backups] : []),
  ]);
  return [...paths].flatMap((path) => {
    const { bavail, blocks, bsize } = statfsSync(path);
    const free = bavail * bsize;
    if (
      free >= AMPLE_FREE_BYTES ||
      (free >= MIN_FREE_BYTES && bavail >= blocks * MIN_FREE_FRACTION)
    )
      return [];
    const size = (free / 1024 ** 3).toFixed(1);
    return [{ key: "disk:" + path, message: "Only " + size + " GiB is free at " + path }];
  });
}

function backupProblems(directory: string, maxAgeHours: number): Problem[] {
  const newest = scheduledBackups(directory)[0];
  if (!newest) return [{ key: "backup", message: "No completed backup was found" }];
  const hours = Math.floor((Date.now() - newest.createdAt) / (60 * 60 * 1000));
  return hours < maxAgeHours
    ? []
    : [{ key: "backup", message: "The newest backup is " + hours + " hours old" }];
}

async function check(backups: string | undefined, maxAgeHours: number) {
  const problems: Problem[] = [];
  const inspect = async (key: string, run: () => Problem[] | Promise<Problem[]>) => {
    try {
      problems.push(...(await run()));
    } catch {
      problems.push({ key, message: "The " + key + " check failed to run" });
    }
  };
  const lock = statSync(operatorLock, { throwIfNoEntry: false });
  // Maintenance stops services on purpose. A lock left behind is a problem of its own.
  const skipped = lock ? ["service", "storage", "readiness", "certificate"] : [];
  if (!lock) await inspect("service", serviceProblems);
  else if (Date.now() - lock.mtimeMs > 60 * 60 * 1000)
    problems.push({
      key: "lock",
      message: "An operator command has held its lock for over an hour",
    });
  if (!lock) await inspect("certificate", certificateProblems);
  await inspect("disk", () => diskProblems(backups));
  if (backups) await inspect("backup", () => backupProblems(backups, maxAgeHours));
  for (const { message } of problems) console.error(message);
  if (problems.length > 0) process.exitCode = 1;
  else if (skipped.length === 0) console.info("All checks passed.");
  if (skipped.length > 0)
    console.info("Maintenance is running. Skipped checks: " + skipped.join(", ") + ".");
  const url = process.env.YAPPER_ALERT_URL;
  if (url) await sendAlert(url, problems, skipped);
}

async function sendAlert(url: string, problems: Problem[], skipped: string[]) {
  // Report a change at once and repeat an unresolved problem daily.
  const statePath = join(
    process.env.STATE_DIRECTORY ?? tmpdir(),
    "yapper-check-" + (process.getuid?.() ?? "host") + "-" + project + ".json",
  );
  let previous: CheckState = { problems: [], sentAt: 0 };
  try {
    previous = parseState(readFileSync(statePath, "utf8"));
  } catch {
    // The first run has no state.
  }
  const alert = nextAlert(previous, problems, skipped, Date.now());
  if (!alert) return;
  const text = "Yapper (" + project + ")" + alert.text;
  try {
    const response = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": "text/plain; charset=utf-8" },
      body: text,
      signal: AbortSignal.timeout(10_000),
    });
    if (!response.ok) throw new Error("Rejected");
  } catch {
    // The URL can carry a token, so it stays out of the output.
    throw new Error("The alert could not be delivered");
  }
  writeFileSync(statePath, JSON.stringify(alert.state), { mode: 0o600 });
}

type Probe = { ready?: boolean } & Record<string, unknown>;
function collectDiagnostics() {
  const statuses = docker(...compose("ps", "--all", "--format", "json")).trim();
  const containers = statuses
    ? statuses.split("\n").flatMap((row) => JSON.parse(row) as unknown)
    : [];
  const inventory = containers.map((row) => {
    const { Service, State, Health, Image } = row as Record<string, unknown>;
    return {
      service: Service,
      state: State,
      health: Health,
      image: typeof Image === "string" ? basename(Image) : "",
    };
  });
  let checks: {
    application?: Probe;
    auth?: Probe;
    media?: Probe;
    unavailable?: boolean;
  } | null = null;
  if (services().some((service) => ["auth", "server", "livekit"].includes(service))) {
    try {
      checks = JSON.parse(
        docker(
          ...compose(
            "run",
            "--rm",
            "--no-deps",
            "--pull",
            "never",
            "-T",
            "--entrypoint",
            "bun",
            "auth",
            "-e",
            `
        const read = async (url, fields) => {
          try {
            const response = await fetch(url, { signal: AbortSignal.timeout(2500) });
            if (!response.ok && response.status !== 503) return { ready: false };
            const body = await response.json();
            return Object.fromEntries(Object.entries(fields)
              .filter(([key, type]) => typeof body[key] === type)
              .map(([key]) => [key, body[key]]));
          } catch { return { ready: false }; }
        };
        const protocol = process.env.AUTH_TLS_CERT_FILE ? "https:" : "http:";
        const [application, auth, media] = await Promise.all([
          read(protocol + "//server:8080/internal/diagnostics", {
            ready: "boolean", database: "boolean", auth: "boolean", media: "boolean", storage: "boolean", eventStreams: "number", activeGrants: "number",
            poolAcquires: "number", poolWaitedAcquires: "number", poolCanceledAcquires: "number", poolAcquireWaitMs: "number",
            databaseBytes: "number", uptimeSeconds: "number", requests: "number", rejectedRequests: "number",
            limitedRequests: "number", failedRequests: "number", requestMs: "number",
          }),
          read(protocol + "//auth:3001/readyz", { ready: "boolean" }),
          fetch(process.env.LIVEKIT_DIAGNOSTICS_URL ?? "http://livekit:7880/", { signal: AbortSignal.timeout(2500) }).then(
            (response) => ({ ready: response.ok }), () => ({ ready: false }),
          ),
        ]);
        console.log(JSON.stringify({ application, auth, media }));
      `,
          ),
        ),
      ) as typeof checks;
    } catch {
      checks = { unavailable: true };
    }
  }
  return { project, collectedAt: new Date().toISOString(), inventory, checks };
}

const operatorLock = join(tmpdir(), "yapper-ops-" + (process.getuid?.() ?? "host") + "-" + project);
async function withOperatorLock(run: () => void | Promise<void>) {
  try {
    mkdirSync(operatorLock, { mode: 0o700 });
  } catch (error) {
    if ((error as NodeJS.ErrnoException).code !== "EEXIST") throw error;
    throw new Error("Another operator command owns " + operatorLock);
  }
  try {
    await run();
  } finally {
    rmdirSync(operatorLock);
  }
}

try {
  if (values.smoke && values.turn) throw new Error("Choose one Compose profile");
  if (values.smoke && values.pqc) throw new Error("The HTTP smoke profile cannot use public PQC");
  if (
    values.recipient !== undefined &&
    (!["backup", "scheduled-backup", "update"].includes(command ?? "") ||
      !/^age1pq1[023456789acdefghjklmnpqrstuvwxyz]+$/.test(values.recipient))
  ) {
    throw new Error("Use --recipient with a backup and supply a hybrid age recipient");
  }
  if (
    values["allow-missing"] &&
    (!["backup", "scheduled-backup", "update"].includes(command ?? "") || values.online)
  ) {
    throw new Error("Use --allow-missing with a coordinated backup or an update");
  }
  if (values.identity !== undefined && command !== "unseal-backup") {
    throw new Error("Use --identity with unseal-backup");
  }
  if (
    values.bucket !== undefined &&
    (command !== "restore" ||
      !values["external-s3"] ||
      !/^[a-z0-9][a-z0-9.-]{1,61}[a-z0-9]$/.test(values.bucket))
  )
    throw new Error("Use --bucket with restore and --external-s3 and name an S3 bucket");
  if ((values.to !== undefined) !== (command === "update"))
    throw new Error("Use --to with update and name the new source revision");
  if (!/^[a-z0-9][a-z0-9_-]*$/.test(project)) throw new Error("Invalid Compose project name");
  const count = (name: "keep" | "max-backup-age") => {
    if (!/^[1-9]\d{0,4}$/.test(values[name]))
      throw new Error("--" + name + " must be a positive whole number");
    return Number(values[name]);
  };
  const directory = archive ? resolve(archive) : undefined;
  switch (command) {
    case "backup":
      if (!directory) throw new Error("Provide a new backup directory");
      if (values.online && values["leave-stopped"])
        throw new Error("Use either --online or --leave-stopped");
      await withOperatorLock(() =>
        backup(
          directory,
          values.recipient,
          values.online ? "online" : values["leave-stopped"] ? "leave-stopped" : "resume",
        ),
      );
      break;
    case "update": {
      const target = values.to;
      if (!directory || !target) throw new Error("Provide a new backup directory and --to");
      await withOperatorLock(() => update(directory, target));
      break;
    }
    case "turn-certificate":
      if (!values.turn) throw new Error("Use turn-certificate with --turn");
      await withOperatorLock(renewTurnCertificate);
      break;
    case "scheduled-backup": {
      if (!directory) throw new Error("Provide the directory that keeps scheduled backups");
      if (values["leave-stopped"]) throw new Error("A scheduled backup always resumes services");
      const keep = count("keep");
      await withOperatorLock(() => scheduledBackup(directory, keep, values.recipient));
      break;
    }
    case "check":
      await check(directory, count("max-backup-age"));
      break;
    case "unseal-backup":
      if (!directory || !output || !values.identity) {
        throw new Error(
          "Provide an encrypted backup directory, a new output directory and --identity",
        );
      }
      await unseal(directory, resolve(output), resolve(values.identity));
      console.info("Decrypted backup checksums verified.");
      break;
    case "verify":
      if (!directory) throw new Error("Provide a backup directory");
      await verify(directory);
      console.info("Archive checksums verified.");
      break;
    case "restore":
      if (!directory) throw new Error("Provide a backup directory");
      await withOperatorLock(() => restore(directory));
      break;
    case "recover-owner":
      await withOperatorLock(recoverOwner);
      break;
    case "diagnostics":
      console.log(JSON.stringify(collectDiagnostics(), null, 2));
      break;
    default:
      throw new Error(
        "Expected backup, scheduled-backup, update, turn-certificate, check, unseal-backup, verify, restore, recover-owner or diagnostics",
      );
  }
} catch (error) {
  // Docker can include interpolated configuration in stderr. Only defined errors are safe to print.
  console.error(
    error instanceof Error && !("stderr" in error) && !("path" in error)
      ? error.message
      : "Operator command failed. Review the local service state.",
  );
  process.exitCode ??= 1;
}
