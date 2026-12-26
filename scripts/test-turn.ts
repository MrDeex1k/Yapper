import assert from "node:assert/strict";
import { spawnSync, type SpawnSyncOptionsWithStringEncoding } from "node:child_process";
import { randomBytes } from "node:crypto";
import { chmod, mkdir, mkdtemp, rm, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";

// Uses the real deployment overlay, but replaces public addresses/certificates
// with disposable fixtures. No production volume, credentials or port is used.
const root = resolve(import.meta.dirname, "..");
type Port = { target: number; published?: string; protocol?: string };
type Volume = { type: string; source: string; target: string; read_only?: boolean };
type Service = {
  image: string;
  user?: string;
  read_only?: boolean;
  cap_drop?: string[];
  security_opt?: string[];
  ports?: Port[];
  environment?: Record<string, string>;
  networks?: Record<string, { ipv4_address?: string; aliases?: string[] }>;
  volumes?: Volume[];
  build?: unknown;
  depends_on?: unknown;
  restart?: string;
  entrypoint?: string[];
};
type Compose = {
  name?: string;
  services: Record<string, Service>;
  networks: Record<string, { name?: string }>;
  volumes?: unknown;
};
const run = (
  command: string,
  args: string[],
  options: Partial<SpawnSyncOptionsWithStringEncoding> = {},
): string => {
  const result = spawnSync(command, args, {
    cwd: root,
    encoding: "utf8",
    stdio: "pipe",
    timeout: 120_000,
    ...options,
  });
  if (result.error || result.status !== 0) {
    // Compose output can contain interpolated secrets. Only explicitly selected
    // test output is inherited; do not print captured command output on failure.
    throw new Error(
      `${command} failed (${result.status ?? (result.error as NodeJS.ErrnoException | undefined)?.code})`,
    );
  }
  return result.stdout?.trim() ?? "";
};
await mkdir(join(root, ".tmp"), { recursive: true });
const dir = await mkdtemp(join(root, ".tmp/turn-test-"));
const project = `yapper-turn-${randomBytes(4).toString("hex")}`;
const fixture = join(dir, "compose.json");
const compose = ["compose", "--project-name", project, "-f", fixture];
let created = false;
try {
  const certs = join(dir, "certs");
  await mkdir(certs, { mode: 0o700 });
  await writeFile(
    join(dir, "openssl.cnf"),
    "[req]\ndistinguished_name=dn\nx509_extensions=ext\nprompt=no\n[dn]\nCN=turn.yapper.test\n[ext]\nsubjectAltName=DNS:turn.yapper.test,DNS:web.yapper.test\nbasicConstraints=critical,CA:TRUE\nkeyUsage=critical,digitalSignature,keyEncipherment,keyCertSign\n",
  );
  run("openssl", [
    "req",
    "-x509",
    "-newkey",
    "rsa:2048",
    "-sha256",
    "-nodes",
    "-days",
    "1",
    "-config",
    join(dir, "openssl.cnf"),
    "-keyout",
    join(certs, "privkey.pem"),
    "-out",
    join(certs, "fullchain.pem"),
  ]);
  // Two different container UIDs read this disposable pair on Linux. Its parent
  // stays private (0700) on the host. Production never shares a key this way.
  await chmod(certs, 0o755);
  for (const name of ["privkey.pem", "fullchain.pem"]) await chmod(join(certs, name), 0o444);
  const secret = () => randomBytes(32).toString("hex");
  const env = {
    ...process.env,
    YAPPER_DOMAIN: "web.yapper.test",
    YAPPER_PUBLIC_IP: "172.30.245.3",
    YAPPER_TURN_DOMAIN: "turn.yapper.test",
    YAPPER_TURN_CERT_DIR: certs,
    YAPPER_TURN_UID: "10002",
    YAPPER_TURN_PROXY_SUBNET: "172.30.245.0/29",
    YAPPER_TURN_PROXY_IP: "172.30.245.2",
    LIVEKIT_API_KEY: "turn-test-key",
    LIVEKIT_API_SECRET: secret(),
    S3_ACCESS_KEY: secret(),
    S3_SECRET_KEY: secret(),
    POSTGRES_PASSWORD: secret(),
    AUTH_DB_PASSWORD: secret(),
    APP_DB_PASSWORD: secret(),
    AUTH_SECRET: secret(),
    AUTH_INTERNAL_SECRET: secret(),
    SETUP_TOKEN: secret(),
    SETUP_TOKEN_EXPIRES_AT: new Date(Date.now() + 3_600_000).toISOString(),
  };
  const config = JSON.parse(
    run(
      "docker",
      [
        "compose",
        "--env-file",
        "/dev/null",
        "-f",
        "compose.yaml",
        "-f",
        "compose.turn.yaml",
        "config",
        "--format",
        "json",
      ],
      { env },
    ),
  ) as Compose;
  const { livekit, ingress, "tls-router": router } = config.services;
  assert(livekit?.ports && ingress?.ports && router?.ports);
  assert(!livekit.ports.some((port) => port.target === 7880));
  assert(!ingress.ports.some((port) => port.target === 443 && port.protocol === "tcp"));
  assert(router.ports.some((port) => port.published === "443" && port.protocol === "tcp"));
  assert(livekit.ports.some((port) => port.target === 7881));
  assert(livekit.ports.some((port) => port.target === 7882));

  const arch = run("docker", ["info", "--format", "{{.Architecture}}"]);
  const architectures: Record<string, string> = {
    aarch64: "arm64",
    arm64: "arm64",
    x86_64: "amd64",
    amd64: "amd64",
  };
  const goarch = architectures[arch];
  assert(goarch, `Unsupported Docker architecture: ${arch}`);
  run("go", ["test", "-c", "-o", join(dir, "turn.test"), "./internal/deployment"], {
    cwd: join(root, "server"),
    env: { ...process.env, GOOS: "linux", GOARCH: goarch, CGO_ENABLED: "0" },
    stdio: "inherit",
  });
  await writeFile(
    join(dir, "Caddyfile"),
    `{
    auto_https off
    import /etc/caddy/proxy.d/*
  }
  https://web.yapper.test {
    tls /test-certs/fullchain.pem /test-certs/privkey.pem
    respond "https-route-ok {http.request.remote.host}"
  }
  `,
  );
  for (const name of ["livekit", "ingress", "tls-router"]) {
    const service = config.services[name];
    assert(service);
    assert.match(service.user ?? "", /^[1-9]\d*:[1-9]\d*$/);
    assert(service.read_only && service.cap_drop?.includes("ALL"));
    assert(service.security_opt?.includes("no-new-privileges:true"));
    delete service.ports;
    delete service.depends_on;
    delete service.build;
    service.restart = "no";
  }
  const turnNetwork = livekit.networks?.["turn-proxy"];
  const ingressNetwork = ingress.networks?.["turn-proxy"];
  assert(turnNetwork && ingressNetwork);
  turnNetwork.ipv4_address = "172.30.245.3";
  ingressNetwork.ipv4_address = "172.30.245.5";
  // Only the isolated test subnet can be a private relay peer. Production
  // retains LiveKit's default denial of private/loopback/link-local peers.
  assert(livekit.environment?.LIVEKIT_CONFIG);
  livekit.environment.LIVEKIT_CONFIG = livekit.environment.LIVEKIT_CONFIG.replace(
    "  enabled: true\n",
    "  enabled: true\n  allow_restricted_peer_cidrs: [172.30.245.0/29]\n",
  );
  const proxyConfig = ingress.volumes?.find(
    (volume) => volume.target === "/etc/caddy/proxy.d/turn.caddyfile",
  );
  assert(proxyConfig);
  ingress.volumes = [
    proxyConfig,
    {
      type: "bind",
      source: join(dir, "Caddyfile"),
      target: "/etc/caddy/Caddyfile",
      read_only: true,
    },
    { type: "bind", source: certs, target: "/test-certs", read_only: true },
  ];
  config.services = Object.fromEntries(
    ["livekit", "ingress", "tls-router"].map((name) => {
      const service = config.services[name];
      assert(service);
      return [name, service];
    }),
  );
  config.services.probe = {
    image: livekit.image,
    user: "10005:10005",
    read_only: true,
    cap_drop: ["ALL"],
    security_opt: ["no-new-privileges:true"],
    entrypoint: ["/test/turn.test", "-test.v", "-test.timeout=40s"],
    environment: {
      YAPPER_TURN_TEST: "1",
      LIVEKIT_API_KEY: env.LIVEKIT_API_KEY,
      LIVEKIT_API_SECRET: env.LIVEKIT_API_SECRET,
    },
    volumes: ["turn.test", "certs/fullchain.pem"].map((file) => ({
      type: "bind",
      source: join(dir, file),
      target: "/test/" + file,
      read_only: true,
    })),
    networks: { "turn-proxy": { ipv4_address: "172.30.245.4" } },
  };
  delete config.name;
  delete config.volumes;
  for (const network of Object.values(config.networks)) delete network.name;
  await writeFile(fixture, JSON.stringify(config), { mode: 0o600 });
  // Pull only upstream images; the ingress image must have been built locally.
  run("docker", [...compose, "pull", "livekit", "tls-router"], { stdio: "inherit" });
  created = true;
  run("docker", [...compose, "up", "-d", "tls-router"], { stdio: "inherit" });
  run("docker", [...compose, "up", "-d", "--wait", "--wait-timeout", "30", "livekit", "ingress"], {
    stdio: "inherit",
  });
  run(
    "docker",
    [
      ...compose,
      "exec",
      "-T",
      "tls-router",
      "haproxy",
      "-c",
      "-f",
      "/usr/local/etc/haproxy/haproxy.cfg",
    ],
    { stdio: "inherit" },
  );
  run("docker", [...compose, "run", "--rm", "--no-deps", "probe"], {
    stdio: "inherit",
    timeout: 60_000,
  });
  console.info(
    "PASS: HTTPS/TURN TLS routing, signaling credentials, authenticated relay, PROXY address and restricted peer rejection.",
  );
} finally {
  try {
    if (created)
      run("docker", [...compose, "down", "--volumes", "--remove-orphans"], { stdio: "inherit" });
  } catch (error) {
    console.error(
      "TURN container cleanup failed:",
      error instanceof Error ? error.message : "Unknown error",
    );
    process.exitCode = 1;
  } finally {
    try {
      await rm(dir, { recursive: true, force: true });
    } catch {
      console.error("TURN temporary directory cleanup failed.");
      process.exitCode = 1;
    }
  }
}
