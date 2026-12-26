import { spawnSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { setImmediate } from "node:timers/promises";
import { fileURLToPath } from "node:url";

// Go tests that another check covers. Any other skipped test fails this run.
const allowedSkips: Record<string, string> = {
  TestTURNDeployment: "needs a TURN deployment: pnpm test:turn",
  TestExternalAuth: "runs in the AUTH integration check",
};
const notCovered = [
  "Chromium E2E: pnpm test:e2e",
  "TURN: pnpm test:turn",
  "Rust desktop and terminal: apps/desktop-gpui/README.md and apps/terminal/README.md",
  "Kotlin, Android, iOS, and macOS: apps/mobile/README.md and apps/apple/README.md",
];

const root = fileURLToPath(new URL("..", import.meta.url));
const suffix = String(process.pid);
const secret = () => randomBytes(32).toString("hex");
const databasePasswords = { auth: secret(), app: secret() };
// Process values take precedence over .env, so no developer secret reaches the fixtures.
const environment: NodeJS.ProcessEnv = {
  ...process.env,
  POSTGRES_PASSWORD: secret(),
  AUTH_DB_PASSWORD: databasePasswords.auth,
  APP_DB_PASSWORD: databasePasswords.app,
  AUTH_SECRET: secret(),
  AUTH_INTERNAL_SECRET: secret(),
  AUTH_BASE_URL: "http://127.0.0.1:5173",
  SETUP_TOKEN: secret(),
  SETUP_TOKEN_EXPIRES_AT: new Date(Date.now() + 3_600_000).toISOString(),
  LIVEKIT_API_KEY: `check${randomBytes(8).toString("hex")}`,
  LIVEKIT_API_SECRET: secret(),
  S3_ACCESS_KEY: `check${randomBytes(8).toString("hex")}`,
  S3_SECRET_KEY: secret(),
  YAPPER_DOMAIN: "127.0.0.1",
  YAPPER_PUBLIC_IP: "127.0.0.1",
  YAPPER_AUTH_IMAGE: `yapper-check-auth:${suffix}`,
  YAPPER_SERVER_IMAGE: `yapper-check-server:${suffix}`,
  YAPPER_INGRESS_IMAGE: `yapper-check-ingress:${suffix}`,
  YAPPER_SMOKE_ORIGIN: "http://127.0.0.1:8090",
};
const fixture = ["-p", `yapper-check-${suffix}`, "-f", "compose.dev.yaml"].concat(
  "-f",
  "test/check-compose.yaml",
);
const stack = ["-p", `yapper-check-stack-${suffix}`, "-f", "compose.yaml"].concat(
  "-f",
  "compose.smoke.yaml",
);

const run = (command: string, args: string[], env: NodeJS.ProcessEnv = environment) => {
  const result = spawnSync(command, args, { cwd: root, env, stdio: "inherit" });
  if (result.error) throw result.error;
  if (result.status !== 0)
    throw new Error(`${command} ${args[0]} exited with ${result.status ?? result.signal}`);
};
const read = (command: string, args: string[]) => {
  const result = spawnSync(command, args, { cwd: root, env: environment, encoding: "utf8" });
  if (result.error || result.status !== 0)
    throw new Error(`${command} ${args.join(" ")} failed: ${result.stderr ?? result.error}`);
  return result.stdout.trim();
};
const compose = (project: string[], ...args: string[]) =>
  run("docker", ["compose", ...project, ...args]);

function checkContainerPermissions(project: string[]) {
  // Include completed migration jobs. Never print the inspected environment.
  const ids = read("docker", ["compose", ...project, "ps", "--all", "--quiet"]);
  if (!ids) throw new Error("No containers to inspect");
  const containers = JSON.parse(read("docker", ["inspect", ...ids.split(/\s+/)])) as {
    Name: string;
    Config: { User: string };
    HostConfig: {
      ReadonlyRootfs: boolean;
      Privileged: boolean;
      CapAdd: string[] | null;
      CapDrop: string[] | null;
      SecurityOpt: string[] | null;
    };
  }[];
  for (const { Name, Config, HostConfig: host } of containers) {
    if (
      !/^[1-9]\d*:[1-9]\d*$/.test(Config.User) ||
      host.Privileged ||
      !host.ReadonlyRootfs ||
      host.CapAdd?.length ||
      !host.CapDrop?.includes("ALL") ||
      !host.SecurityOpt?.includes("no-new-privileges:true")
    )
      throw new Error(`Unexpected container permissions for ${Name}`);
  }
  console.info(
    `Verified non-root users and runtime restrictions for ${containers.length} containers.`,
  );
}

// Child processes get the same terminal signal; staying alive here lets the cleanup run.
let interrupted = false;
for (const signal of ["SIGINT", "SIGTERM"] as const) process.on(signal, () => (interrupted = true));

const results: { name: string; seconds: string; result: string }[] = [];
const check = async (name: string, body: () => void) => {
  // A signal that arrived during the previous synchronous child is delivered here.
  await setImmediate();
  if (interrupted) return false;
  console.info(`\n== ${name}`);
  const started = performance.now();
  let result = "pass";
  try {
    body();
  } catch (error) {
    result = `FAIL: ${error instanceof Error ? error.message : String(error)}`;
    console.error(result);
  }
  results.push({ name, seconds: ((performance.now() - started) / 1000).toFixed(1), result });
  return result === "pass";
};

type TestEvent = { Action: string; Package: string; Test?: string; Output?: string };
const goTests = (env: NodeJS.ProcessEnv) => {
  const tests = spawnSync("go", ["test", "-race", "-count=1", "-json", "./..."], {
    cwd: new URL("../server", import.meta.url),
    env,
    encoding: "utf8",
    maxBuffer: 256 * 1024 * 1024,
    stdio: ["ignore", "pipe", "inherit"],
  });
  if (tests.error) throw tests.error;
  const events = tests.stdout
    .split("\n")
    .filter((line) => line.startsWith("{"))
    .map((line) => JSON.parse(line) as TestEvent);
  const named = (action: string) =>
    events.filter((event) => event.Action === action && event.Test).map((event) => event.Test!);
  const skipped = named("skip");
  console.info(
    `${named("pass").length} passed, ${named("fail").length} failed, ${skipped.length} skipped`,
  );
  for (const name of skipped)
    console.info(`skipped ${name}: ${allowedSkips[name] ?? "not allowed"}`);
  if (tests.status !== 0) {
    const failed = new Set(named("fail"));
    process.stdout.write(
      events
        .filter((event) => event.Output && (!event.Test || failed.has(event.Test)))
        .map((event) => event.Output)
        .join(""),
    );
    throw new Error(`go test exited with ${tests.status ?? tests.signal}`);
  }
  const unexpected = skipped.filter((name) => !(name in allowedSkips));
  if (unexpected.length) throw new Error(`Unexpected skipped tests: ${unexpected.join(", ")}`);
};

const versions = () => {
  const wrong = [
    { file: ".node-version", actual: process.versions.node },
    { file: ".bun-version", actual: read("bun", ["--version"]) },
    { file: ".go-version", actual: read("go", ["env", "GOVERSION"]).replace(/^go/, "") },
  ].flatMap(({ file, actual }) => {
    const pinned = readFileSync(new URL(`../${file}`, import.meta.url), "utf8").trim();
    return actual === pinned ? [] : [`${file} pins ${pinned}, found ${actual}`];
  });
  if (wrong.length) throw new Error(wrong.join("; "));
};

const cleanUp = () => {
  for (const project of [fixture, stack])
    spawnSync("docker", ["compose", ...project, "down", "--volumes", "--remove-orphans"], {
      cwd: root,
      env: environment,
      stdio: "ignore",
    });
  const images = ["auth", "server", "ingress"].map((name) => `yapper-check-${name}:${suffix}`);
  spawnSync("docker", ["image", "rm", ...images], { stdio: "ignore" });
};
try {
  await check("Pinned tool versions", versions);
  await check("pnpm check", () => run("pnpm", ["check"], process.env));
  await check("Go static analysis", () => run("./scripts/check-go-analysis.sh", []));
  const ready = await check("Disposable PostgreSQL, LiveKit, and RustFS", () => {
    compose(fixture, "up", "--detach", "--wait");
    checkContainerPermissions(fixture);
  });
  if (ready) {
    const address = (service: string, port: string) =>
      read("docker", ["compose", ...fixture, "port", service, port]);
    const postgres = address("postgres", "5432");
    const livekit = `http://${address("livekit", "7880")}`;
    const databases = {
      ...environment,
      AUTH_DATABASE_URL: `postgres://yapper_auth:${databasePasswords.auth}@${postgres}/yapper_auth`,
      TEST_DATABASE_URL: `postgres://yapper_app:${databasePasswords.app}@${postgres}/yapper_app`,
      LIVEKIT_INTERNAL_URL: livekit,
      TEST_LIVEKIT_URL: livekit,
      TEST_S3_URL: `http://${address("rustfs", "9000")}`,
      TEST_S3_ACCESS_KEY: environment.S3_ACCESS_KEY,
      TEST_S3_SECRET_KEY: environment.S3_SECRET_KEY,
    };
    await check("Go tests with PostgreSQL, LiveKit, and RustFS", () => goTests(databases));
    await check("AUTH integration", () => run("bun", ["apps/auth/test/integration.ts"], databases));
  }
  await check("Container stack and API contract", () => {
    // Both migration jobs reuse these images. Building their targets again
    // under the same tags leaves untagged images after test cleanup.
    compose(stack, "build", "auth", "server", "ingress");
    compose(stack, "up", "--no-build", "--detach", "--wait");
    checkContainerPermissions(stack);
    run(process.execPath, ["scripts/test-containers.ts"]);
    // A blanket restart races the one-shot migrations against PostgreSQL startup.
    compose(stack, "stop");
    compose(stack, "up", "--no-build", "--detach", "--wait");
    run(process.execPath, ["scripts/test-containers.ts", "--verify-persistence"]);
  });
} finally {
  cleanUp();
}

await setImmediate();
console.table(results);
if (interrupted) console.error("Interrupted: the remaining checks did not run.");
console.info(`Not covered here:\n${notCovered.map((item) => `- ${item}`).join("\n")}`);
if (interrupted || results.some(({ result }) => result !== "pass")) process.exitCode = 1;
