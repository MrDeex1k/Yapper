import { spawnSync, type SpawnSyncReturns } from "node:child_process";
import { randomBytes, randomUUID } from "node:crypto";
import { mkdtempSync, rmSync } from "node:fs";
import { writeFile, readFile, mkdir } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import assert from "node:assert/strict";
import type { components } from "../packages/api/src/generated.ts";
import { checkResponse, contractCoverage } from "./api-contract.ts";
type Schemas = components["schemas"];
type Guest = { id: string; cookie: string };
type SmokeState = { channel: string; guest: Guest; file: string };
type RequestOptions = {
  method?: string;
  body?: unknown;
  cookie?: string;
  token?: string;
  clientIpHeader?: string;
};
await mkdir(".tmp", { recursive: true });
const base = process.env.YAPPER_SMOKE_ORIGIN ?? "http://127.0.0.1:8090";
const password = randomBytes(24).toString("hex");
const call = async <T = Record<string, unknown>>(
  path: string,
  { body, cookie, token, clientIpHeader, method }: RequestOptions = {},
) => {
  const verb = method ?? (body === undefined ? "GET" : "POST");
  const response = await fetch(base + path, {
    method: verb,
    headers: {
      Origin: base,
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      ...(cookie ? { Cookie: cookie } : {}),
      ...(clientIpHeader ? { "X-Yapper-Client-IP": clientIpHeader } : {}),
      ...(token ? { Authorization: `Bearer ${token}` } : {}),
    },
    ...(body === undefined ? {} : { body: JSON.stringify(body) }),
  });
  const text = await response.text();
  let data: unknown;
  try {
    data = JSON.parse(text);
  } catch {
    data = null;
  }
  checkResponse(verb, path, response.status, data);
  return {
    response,
    get data(): T {
      assert(data !== null && typeof data === "object", `Missing JSON response for ${path}`);
      return data as T;
    },
  };
};
// One pixel.
const picture = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==",
  "base64",
);
const document = Buffer.from("Stored through the container stack.\n");
/** Sends or reads the bytes of an attachment, which `call` cannot represent. */
const transfer = async (
  id: string,
  cookie: string,
  { body, range }: { body?: Buffer; range?: string } = {},
) => {
  const path = `/api/v1/attachments/${id}/content`;
  const method = body ? "PUT" : "GET";
  const response = await fetch(base + path, {
    method,
    headers: { Origin: base, Cookie: cookie, ...(range ? { Range: range } : {}) },
    ...(body ? { body: new Uint8Array(body) } : {}),
  });
  const bytes = Buffer.from(await response.arrayBuffer());
  const json = response.headers.get("Content-Type")?.startsWith("application/json");
  const data: unknown = json ? JSON.parse(bytes.toString()) : null;
  checkResponse(method, path, response.status, data);
  return { response, bytes, data };
};
const upload = async (name: string, body: Buffer, cookie: string) => {
  const reserved = await call<Schemas["Attachment"]>("/api/v1/attachments", {
    body: { name, size: body.length },
    cookie,
  });
  expect(reserved.response.status, 201, `reserve ${name}`);
  const stored = await transfer(reserved.data.id, cookie, { body });
  expect(stored.response.status, 200, `upload ${name}`);
  return stored.data as Schemas["Attachment"];
};
const expect = (actual: unknown, expected: unknown, label: string) => {
  if (actual !== expected) throw new Error(`${label}: ${actual} != ${expected}`);
};
const waitForEvent = (socket: WebSocket, type: string) =>
  new Promise<void>((resolve, reject) => {
    const controller = new AbortController();
    const { signal } = controller;
    const timeout = setTimeout(() => {
      controller.abort();
      reject(new Error(`WebSocket event timeout: ${type}`));
    }, 5000);
    socket.addEventListener(
      "message",
      (event) => {
        const envelope = JSON.parse(String(event.data)) as { type?: string };
        if (envelope.type !== type) return;
        clearTimeout(timeout);
        controller.abort();
        resolve();
      },
      { signal },
    );
    socket.addEventListener(
      "error",
      () => {
        clearTimeout(timeout);
        controller.abort();
        reject(new Error(`WebSocket error before ${type}`));
      },
      { signal },
    );
    socket.addEventListener(
      "close",
      () => {
        clearTimeout(timeout);
        controller.abort();
        reject(new Error(`WebSocket closed before ${type}`));
      },
      { signal },
    );
  });

const readVarint = (bytes: Uint8Array, start: number): [number, number] => {
  let result = 0;
  let shift = 0;
  let offset = start;
  while (offset < bytes.length) {
    const byte = bytes[offset++]!;
    result += (byte & 0x7f) * 2 ** shift;
    if ((byte & 0x80) === 0) return [result, offset];
    shift += 7;
    if (shift > 53) throw new Error("Protobuf varint exceeds safe integer range");
  }
  throw new Error("Truncated protobuf varint");
};

const readProtobufFields = (bytes: Uint8Array): Map<number, Uint8Array[]> => {
  const fields = new Map<number, Uint8Array[]>();
  let offset = 0;
  while (offset < bytes.length) {
    const [tag, afterTag] = readVarint(bytes, offset);
    offset = afterTag;
    const fieldNumber = Math.floor(tag / 8);
    const wireType = tag & 7;
    if (fieldNumber <= 0) throw new Error("Invalid protobuf field number");
    if (wireType === 0) {
      [, offset] = readVarint(bytes, offset);
    } else if (wireType === 1) {
      offset += 8;
    } else if (wireType === 2) {
      const [length, afterLen] = readVarint(bytes, offset);
      offset = afterLen;
      if (offset + length > bytes.length)
        throw new Error("Truncated protobuf length-delimited field");
      const slice = bytes.subarray(offset, offset + length);
      offset += length;
      const list = fields.get(fieldNumber) ?? [];
      list.push(slice);
      fields.set(fieldNumber, list);
    } else if (wireType === 5) {
      offset += 4;
    } else {
      throw new Error(`Unsupported protobuf wire type: ${wireType}`);
    }
    if (offset > bytes.length) throw new Error("Truncated protobuf field");
  }
  return fields;
};

const utf8 = new TextDecoder();

// Canonical livekit.SignalResponse (field 1 = join: JoinResponse { 1: Room { 2: name }, 2: ParticipantInfo { 2: identity } }).
const decodeLiveKitJoin = (bytes: Uint8Array): { roomName: string; identity: string } | null => {
  const signal = readProtobufFields(bytes);
  const joinPayload = signal.get(1)?.[0];
  if (!joinPayload) return null;
  const join = readProtobufFields(joinPayload);
  const roomPayload = join.get(1)?.[0];
  const participantPayload = join.get(2)?.[0];
  const roomName = roomPayload
    ? utf8.decode(readProtobufFields(roomPayload).get(2)?.[0] ?? new Uint8Array())
    : "";
  const identity = participantPayload
    ? utf8.decode(readProtobufFields(participantPayload).get(2)?.[0] ?? new Uint8Array())
    : "";
  return { roomName, identity };
};

const waitForLiveKitJoin = (socket: WebSocket, expectedRoom: string, expectedIdentity: string) =>
  new Promise<{ roomName: string; identity: string }>((resolveJoin, rejectJoin) => {
    socket.binaryType = "arraybuffer";
    const controller = new AbortController();
    const { signal } = controller;
    const finish = (fn: () => void) => {
      clearTimeout(timeout);
      controller.abort();
      fn();
    };
    const timeout = setTimeout(() => {
      finish(() => rejectJoin(new Error("LiveKit signaling timeout waiting for JoinResponse")));
    }, 5000);
    socket.addEventListener(
      "message",
      (event) => {
        if (!(event.data instanceof ArrayBuffer)) return;
        try {
          const joined = decodeLiveKitJoin(new Uint8Array(event.data));
          if (!joined) return;
          expect(joined.roomName, expectedRoom, "LiveKit JoinResponse room name");
          expect(joined.identity, expectedIdentity, "LiveKit JoinResponse participant identity");
          finish(() => resolveJoin(joined));
        } catch (error) {
          finish(() => rejectJoin(error instanceof Error ? error : new Error(String(error))));
        }
      },
      { signal },
    );
    socket.addEventListener(
      "error",
      () => {
        finish(() =>
          rejectJoin(new Error("LiveKit signaling WebSocket error before JoinResponse")),
        );
      },
      { signal },
    );
    socket.addEventListener(
      "close",
      (event) => {
        finish(() =>
          rejectJoin(
            new Error(`LiveKit signaling closed before JoinResponse (code ${event.code})`),
          ),
        );
      },
      { signal },
    );
  });

const verifyInternalTls = () => {
  const project = process.env.YAPPER_SMOKE_PROJECT ?? "yapper";
  const tlsDir = process.env.YAPPER_INTERNAL_TLS_DIR;
  assert(tlsDir, "YAPPER_INTERNAL_TLS_DIR is required for --verify-internal-tls");
  const caFile = join(resolve(tlsDir), "ca.crt");
  const runDocker = (args: string[], label: string) => {
    const out = spawnSync("docker", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"] });
    if (out.error || out.status !== 0) {
      throw new Error(
        `${label} failed (${out.status ?? (out.error as NodeJS.ErrnoException | undefined)?.code}): ${(out.stderr || out.stdout || "").trim()}`,
      );
    }
    return out.stdout.trim();
  };
  const authContainer = runDocker(
    [
      "ps",
      "--quiet",
      "--filter",
      `label=com.docker.compose.project=${project}`,
      "--filter",
      "label=com.docker.compose.service=auth",
    ],
    "locate auth container",
  ).split(/\s+/)[0];
  assert(authContainer, `No running auth container in Compose project ${project}`);
  const authImage = runDocker(
    ["inspect", "-f", "{{.Config.Image}}", authContainer],
    "inspect auth image",
  );
  const pgContainer = runDocker(
    [
      "ps",
      "--quiet",
      "--filter",
      `label=com.docker.compose.project=${project}`,
      "--filter",
      "label=com.docker.compose.service=postgres",
    ],
    "locate postgres container",
  ).split(/\s+/)[0];
  assert(pgContainer, `No running postgres container in Compose project ${project}`);

  const probeScript = `
    import tls from "node:tls";
    import { readFileSync } from "node:fs";
    const ca = readFileSync("/run/yapper-tls/ca.crt", "utf8");
    const handshake = (opts) =>
      new Promise((resolve, reject) => {
        const socket = tls.connect({ timeout: 3000, ...opts }, () => {
          const protocol = socket.getProtocol();
          socket.end();
          resolve(protocol);
        });
        socket.once("error", (err) => { socket.destroy(); reject(err); });
        socket.once("timeout", () => { socket.destroy(); reject(new Error("TLS timeout")); });
      });
    // Every classical TLS 1.3 group offered by Bun's BoringSSL must be refused by the server.
    // Go and BoringSSL servers cannot negotiate X448 or FFDHE, and PostgreSQL's groups are read below.
    const classicalGroups = ["X25519", "P-256", "P-384", "P-521"];
    const targets = [
      { host: "server", port: 8080, plainPath: "/api/v1/health" },
      { host: "auth", port: 3001, plainPath: "/readyz" },
      { host: "livekit", port: 9443, plainPath: "/" },
    ];
    for (const { host, port, plainPath } of targets) {
      const proto = await handshake({
        host,
        port,
        servername: host,
        ca,
        minVersion: "TLSv1.3",
        ecdhCurve: "X25519MLKEM768",
      });
      if (proto !== "TLSv1.3") throw new Error(host + " negotiated " + proto);
      for (const group of classicalGroups) {
        let classicalAccepted = false;
        try {
          await handshake({ host, port, servername: host, ca, minVersion: "TLSv1.3", ecdhCurve: group });
          classicalAccepted = true;
        } catch (error) {
          // A local configuration error would mean the group was never offered.
          if (!/ALERT_HANDSHAKE_FAILURE/.test(String(error?.code))) {
            throw new Error(host + " did not refuse " + group + " with a handshake failure: " + (error?.code ?? error));
          }
        }
        if (classicalAccepted) throw new Error(host + " accepted classical-only " + group);
      }
      let tls12Accepted = false;
      try {
        await handshake({ host, port, servername: host, ca, maxVersion: "TLSv1.2" });
        tls12Accepted = true;
      } catch {}
      if (tls12Accepted) throw new Error(host + " accepted TLS 1.2");
      let untrustedAccepted = false;
      try {
        await handshake({ host, port, servername: host, minVersion: "TLSv1.3", ecdhCurve: "X25519MLKEM768" });
        untrustedAccepted = true;
      } catch {}
      if (untrustedAccepted) throw new Error(host + " accepted without fixture CA");
      const plaintextResponse = await fetch("http://" + host + ":" + port + plainPath, {
        redirect: "manual",
        signal: AbortSignal.timeout(2000),
      }).catch(() => undefined);
      // Go's TLS listener can respond in plaintext to explain that it requires HTTPS.
      if (plaintextResponse && (plaintextResponse.status !== 400 ||
          (await plaintextResponse.text()).trim() !== "Client sent an HTTP request to an HTTPS server.")) {
        throw new Error(host + " served an HTTP response without TLS (" + plaintextResponse.status + ")");
      }
    }
    let livekitPlain = false;
    try {
      await fetch("http://livekit:7880/", { signal: AbortSignal.timeout(2000) });
      livekitPlain = true;
    } catch {}
    if (livekitPlain) throw new Error("livekit accepted plaintext port 7880");
    console.log("internal-tls-services-ok");
  `;
  const probeOut = runDocker(
    [
      "run",
      "--rm",
      "--network",
      `${project}_default`,
      "-v",
      `${caFile}:/run/yapper-tls/ca.crt:ro`,
      "--entrypoint",
      "bun",
      authImage,
      "-e",
      probeScript,
    ],
    "internal TLS service probe",
  );
  assert(
    probeOut.includes("internal-tls-services-ok"),
    `Unexpected internal TLS probe output: ${probeOut}`,
  );

  const pgImage = runDocker(
    ["inspect", "-f", "{{.Config.Image}}", pgContainer],
    "inspect postgres image",
  );
  const pgPassword = process.env.APP_DB_PASSWORD;
  assert(pgPassword, "APP_DB_PASSWORD is required for --verify-internal-tls");
  // A valid CA that did not issue the PostgreSQL certificate must fail certificate verification.
  const untrustedDir = mkdtempSync(join(tmpdir(), "yapper-untrusted-ca-"));
  const untrustedCa = join(untrustedDir, "ca.crt");
  let pgCheck: SpawnSyncReturns<string>;
  try {
    const generated = spawnSync(
      "openssl",
      [
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:P-256",
        "-nodes",
        "-days",
        "1",
        "-subj",
        "/CN=Yapper untrusted smoke CA",
        "-addext",
        "basicConstraints=critical,CA:TRUE",
        "-addext",
        "keyUsage=critical,keyCertSign",
        "-keyout",
        join(untrustedDir, "ca.key"),
        "-out",
        untrustedCa,
      ],
      { encoding: "utf8", stdio: ["ignore", "ignore", "pipe"] },
    );
    if (generated.error || generated.status !== 0) {
      throw new Error(`Could not create the untrusted CA fixture: ${generated.stderr?.trim()}`);
    }
    // PostgreSQL TLS checks over TCP from a disposable container on the project network (never printing passwords).
    pgCheck = spawnSync(
      "docker",
      [
        "run",
        "--rm",
        "--network",
        `${project}_default`,
        "-v",
        `${caFile}:/run/yapper-tls/ca.crt:ro`,
        "-v",
        `${untrustedCa}:/run/yapper-tls/untrusted-ca.crt:ro`,
        "-e",
        "PGPASSWORD",
        "--entrypoint",
        "sh",
        pgImage,
        "-ec",
        [
          'if PGSSLMODE=disable psql -h postgres -p 5432 -U yapper_app -d yapper_app -c "SELECT 1" >/dev/null 2>&1; then echo "plaintext-accepted"; exit 1; fi',
          'if untrusted=$(PGSSLMODE=verify-full PGSSLROOTCERT=/run/yapper-tls/untrusted-ca.crt psql -h postgres -p 5432 -U yapper_app -d yapper_app -c "SELECT 1" 2>&1); then echo "untrusted-accepted"; exit 1; fi',
          'case "$untrusted" in *"certificate verify failed"*) ;; *) echo "untrusted-ca-unexpected: $untrusted"; exit 1 ;; esac',
          'PGSSLMODE=verify-full PGSSLROOTCERT=/run/yapper-tls/ca.crt psql -h postgres -p 5432 -U yapper_app -d yapper_app -tAc "SELECT ssl, version FROM pg_stat_ssl WHERE pid = pg_backend_pid()"',
        ].join("\n"),
      ],
      {
        encoding: "utf8",
        env: { ...process.env, PGPASSWORD: pgPassword },
        stdio: ["ignore", "pipe", "pipe"],
      },
    );
  } finally {
    rmSync(untrustedDir, { recursive: true, force: true });
  }
  if (pgCheck.error || pgCheck.status !== 0) {
    throw new Error(
      `PostgreSQL internal TLS check failed: ${(pgCheck.stderr || pgCheck.stdout || "").trim()}`,
    );
  }
  expect(pgCheck.stdout.trim(), "t|TLSv1.3", "PostgreSQL internal TLS state");
  const pgGroups = runDocker(
    ["exec", "-u", "postgres", pgContainer, "psql", "-U", "postgres", "-tAc", "SHOW ssl_groups"],
    "inspect PostgreSQL ssl_groups",
  );
  expect(pgGroups, "X25519MLKEM768", "PostgreSQL ssl_groups");
  console.info(
    "PASS: internal TLS verified (hybrid-only X25519MLKEM768, CA trust, plaintext rejection, PostgreSQL TLS 1.3).",
  );
};

if (process.argv.includes("--internal-tls-only")) {
  verifyInternalTls();
  process.exit(0);
}
// Restart returns before PostgreSQL and dependent services are necessarily ready.
const deadline = Date.now() + 30_000;
for (;;) {
  try {
    const response = await fetch(base + "/api/v1/state", { signal: AbortSignal.timeout(2000) });
    if (response.ok) break;
  } catch {
    /* Retry only during the bounded startup window. */
  }
  if (Date.now() >= deadline) throw new Error("Container installation did not become ready");
  await new Promise((resolve) => setTimeout(resolve, 250));
}
if (process.argv.includes("--verify-persistence")) {
  const saved = JSON.parse(await readFile(".tmp/container-smoke-state.json", "utf8")) as SmokeState;
  const me = await call<Schemas["Me"]>("/api/v1/me", { cookie: saved.guest.cookie });
  expect(me.response.status, 200, "restored guest");
  expect(me.data.participant.id, saved.guest.id, "restored identity");
  const history = await call<{ messages: Schemas["Message"][] }>(
    `/api/v1/channels/${saved.channel}/messages`,
    {
      cookie: saved.guest.cookie,
    },
  );
  expect(history.data.messages.length, 2, "restored history");
  expect(history.data.messages[0]?.attachments[0]?.id, saved.file, "restored attachment");
  const [reaction] = history.data.messages[0]!.reactions;
  expect(reaction?.emoji, "❤️", "restored reaction");
  expect(reaction?.participants[1]?.id, saved.guest.id, "restored reaction order");
  const poll = history.data.messages[1]!.poll;
  assert(poll?.closedAt, "The restored poll is open");
  assert.deepEqual(
    poll.options.map(({ text, voters }) => [
      text,
      voters.map((index) => poll.voters[index]!.nickname),
    ]),
    [
      ["Da Grasso", []],
      ["Pizza Hut", ["Guest Two", "Guest One"]],
    ],
  );
  const file = await transfer(saved.file, saved.guest.cookie);
  assert(file.bytes.equals(document), "The restored file differs");
  console.info(
    "PASS: guest identity, committed message, its file, its reactions and a poll survived.",
  );
  if (process.argv.includes("--verify-internal-tls")) verifyInternalTls();
  process.exit(0);
}
const setup = {
  token: process.env.SETUP_TOKEN,
  username: "smokeowner",
  password,
  name: "Container smoke",
};
let result = await call("/api/v1/setup", { body: setup });
expect(result.response.status, 201, "setup");
await writeFile(
  ".tmp/container-smoke-credentials.json",
  JSON.stringify({ username: "smokeowner", password }),
  { mode: 0o600 },
);
expect((await call("/api/v1/setup", { body: setup })).response.status, 409, "reused setup");
result = await call("/api/auth/sign-in/username", { body: { username: "smokeowner", password } });
expect(result.response.status, 200, "owner login");
const ownerCookie = result.response.headers
  .getSetCookie()
  .map((c) => c.split(";")[0])
  .join("; ");
const token = (await call<{ token: string }>("/api/auth/token", { cookie: ownerCookie })).data
  .token;
const me = (await call<Schemas["Me"]>("/api/v1/me", { token })).data;
const textChannel = me.channels.find((c) => c.kind === "text");
assert(textChannel, "Default text channel is required");
const channel = textChannel.id;
const guests: Guest[] = [];
for (const nickname of ["Guest One", "Guest Two"]) {
  const invitation = (await call<{ token: string }>("/api/v1/invitations", { body: {}, token }))
    .data.token;
  const joined = await call<{ id: string }>("/api/v1/guests", { body: { nickname, invitation } });
  expect(joined.response.status, 201, "guest admission");
  guests.push({
    id: joined.data.id,
    cookie: joined.response.headers
      .getSetCookie()
      .map((c) => c.split(";")[0])
      .join("; "),
  });
  const replay = await call<Schemas["Error"]>("/api/v1/guests", {
    body: { nickname: "replay", invitation },
  });
  expect(replay.response.status, 403, "invite replay");
  expect(replay.data.code, "invalid_invitation", "invite replay code");
}
const [firstGuest, secondGuest] = guests;
assert(firstGuest && secondGuest, "Two admitted guests are required");
expect(
  (await call("/api/v1/invitations", { body: {}, cookie: firstGuest.cookie })).response.status,
  403,
  "guest admin boundary",
);
expect(
  (await call("/api/v1/invitations", { cookie: firstGuest.cookie })).response.status,
  403,
  "guest cannot list invitations",
);
expect(
  (await call("/api/v1/admission", { body: { openAdmission: true }, cookie: firstGuest.cookie }))
    .response.status,
  403,
  "guest cannot open admission",
);
expect(
  (await call("/api/v1/invitations", { body: { maxUses: -1 }, token })).response.status,
  400,
  "negative invitation limit",
);
const unlimited = await call<Schemas["Invitation"]>("/api/v1/invitations", {
  body: { expiresInHours: 0, maxUses: 0 },
  token,
});
expect(unlimited.response.status, 201, "create unlimited invitation");
const list = await call<Schemas["Invitations"]>("/api/v1/invitations", { token });
expect(list.response.status, 200, "list invitations");
const invitation = list.data.invitations.find(
  (item) => item.remaining === null && item.expiresAt === null,
);
assert(invitation, "Unlimited invitation is listed");
assert(!("token" in invitation), "Invitation codes are never listed");
const revokePath = `/api/v1/invitations/${invitation.id}/revoke`;
expect(
  (await call(revokePath, { body: {}, cookie: firstGuest.cookie })).response.status,
  403,
  "guest revoke denied",
);
const invited = await call("/api/v1/guests", {
  body: { nickname: "Invited guest", invitation: unlimited.data.token },
});
expect(invited.response.status, 201, "unlimited invitation accepted");
expect(
  (await call(revokePath, { body: {}, token })).response.status,
  200,
  "owner revoked invitation",
);
expect(
  (
    await call("/api/v1/guests", {
      body: { nickname: "Late guest", invitation: unlimited.data.token },
    })
  ).response.status,
  403,
  "revoked invitation denied",
);
expect(
  (await call("/api/v1/admission", { body: { openAdmission: true }, token })).response.status,
  200,
  "open admission",
);
expect(
  (await call<Schemas["State"]>("/api/v1/state")).data.openAdmission,
  true,
  "open mode is public",
);
const walkIn = await call<Schemas["Participant"]>("/api/v1/guests", {
  body: { nickname: "Walk-in guest" },
});
expect(walkIn.response.status, 201, "open admission without a code");
expect(
  (await call("/api/v1/admission", { body: { openAdmission: false }, token })).response.status,
  200,
  "close admission",
);
const walkInCookie = walkIn.response.headers
  .getSetCookie()
  .map((cookie) => cookie.split(";")[0])
  .join("; ");
expect(
  (await call<Schemas["Me"]>("/api/v1/me", { cookie: walkInCookie })).data.participant.id,
  walkIn.data.id,
  "existing membership survives closing",
);
expect(
  (await call("/api/v1/guests", { body: { nickname: "Blocked guest" } })).response.status,
  403,
  "closed admission requires a code again",
);
console.info(
  "PASS: owner-only admission settings, invitation listing and revocation, preserved memberships.",
);
const catalogPath = "/api/v1/categories";
expect(
  (await call(catalogPath, { body: { name: "Bad" }, cookie: firstGuest.cookie })).response.status,
  403,
  "guest catalog write",
);
expect(
  (await call(catalogPath, { body: { name: "Community" }, token })).response.status,
  200,
  "owner category",
);
const catalog = (await call<Schemas["Me"]>("/api/v1/me", { cookie: firstGuest.cookie })).data;
const category = catalog.categories.find((item) => item.name === "Community");
assert(category, "Connected member can fetch changed catalog");
expect(
  (
    await call("/api/v1/channels", {
      body: { name: "updates", kind: "text", categoryId: category.id },
      token,
    })
  ).response.status,
  200,
  "owner channel",
);
const added = (await call<Schemas["Me"]>("/api/v1/me", { token })).data.channels.find(
  (item) => item.name === "updates",
);
assert(added && added.categoryId === category.id);
const addedPath = "/api/v1/channels/" + added.id;
expect(
  (
    await call(addedPath, {
      method: "PATCH",
      body: { name: "renamed updates" },
      token,
    })
  ).response.status,
  200,
  "partial channel update",
);
const changedChannel = (await call<Schemas["Me"]>("/api/v1/me", { token })).data.channels.find(
  (item) => item.id === added.id,
);
assert.equal(changedChannel?.name, "renamed updates");
assert.equal(changedChannel?.categoryId, category.id);
for (const cursor of ["no", "-1", "1&before=2", "%", "9223372036854775808"]) {
  expect(
    (await call(addedPath + "/timeline?before=" + cursor, { token })).response.status,
    400,
    "malformed timeline cursor",
  );
}
expect(
  (await call(addedPath + "/timeline?before=2147483648", { token })).response.status,
  200,
  "a timeline cursor wider than an integer is valid",
);

expect(
  (await call(`/api/v1/channels/${added.id}/archive`, { body: {}, token })).response.status,
  200,
  "archive channel",
);
const archivedWrite = await call<Schemas["Error"]>(`/api/v1/channels/${added.id}/messages`, {
  body: { requestId: randomUUID(), body: "Blocked" },
  cookie: firstGuest.cookie,
});
expect(archivedWrite.response.status, 403, "reject archived write");
expect(archivedWrite.data.code, "channel_archived", "archived write code");
for (const [label, path, body] of [
  ["rename category", `/api/v1/categories/${category.id}`, { name: "Community team" }],
  ["move category", `/api/v1/categories/${category.id}/move`, { direction: -1 }],
  ["rename channel", `/api/v1/channels/${channel}`, { name: "general" }],
  ["move channel", `/api/v1/channels/${channel}/move`, { direction: 1 }],
  ["delete channel", `/api/v1/channels/${added.id}/delete`, {}],
] as const) {
  expect((await call(path, { body, token })).response.status, 200, label);
}
console.info(
  "PASS: authorized category and channel writes, preserved default channel, read-only archival.",
);
const storedFile = await upload("notatki.txt", document, firstGuest.cookie);
const storedPicture = await upload("pixel.png", picture, firstGuest.cookie);
assert.deepEqual(storedPicture.image, { type: "image/png", width: 1, height: 1 });
expect(
  (await transfer(storedFile.id, secondGuest.cookie)).response.status,
  410,
  "an unsent file stays private",
);
const send = {
  requestId: randomUUID(),
  body: "Persisted through the container stack.",
  attachments: [storedFile.id, storedPicture.id],
};
const results = await Promise.all(
  Array.from({ length: 5 }, () =>
    call<Schemas["Message"]>(`/api/v1/channels/${channel}/messages`, {
      body: send,
      cookie: firstGuest.cookie,
    }),
  ),
);
for (const r of results) expect(r.response.status, 200, "send retry");
expect(new Set(results.map((r) => r.data.id)).size, 1, "deduplication");
const history = (
  await call<{ messages: Schemas["Message"][] }>(`/api/v1/channels/${channel}/messages`, {
    cookie: secondGuest.cookie,
  })
).data.messages;
expect(history.length, 1, "shared history");
assert.deepEqual(history[0]!.attachments, [storedFile, storedPicture]);
const search = (cookie: string, query = "PERSISTED container") =>
  call<Schemas["SearchPage"]>("/api/v1/messages/search", {
    body: { query },
    cookie,
  });
const found = await search(secondGuest.cookie);
expect(found.response.status, 200, "search");
assert.deepEqual(
  found.data.results.map((result) => result.sequence),
  [history[0]!.sequence],
);
const foundByFile = await search(secondGuest.cookie, storedFile.name);
expect(foundByFile.response.status, 200, "file search");
assert.deepEqual(
  foundByFile.data.results.map((result) => result.sequence),
  [history[0]!.sequence],
);
const around = await call<{ messages: Schemas["Message"][] }>(
  `/api/v1/channels/${channel}/timeline?around=${history[0]!.sequence}`,
  { cookie: secondGuest.cookie },
);
expect(around.response.status, 200, "timeline around");
assert.deepEqual(
  around.data.messages.map((message) => message.sequence),
  [history[0]!.sequence],
);
expect((await search("")).response.status, 403, "search without access");
for (const guest of [secondGuest, firstGuest]) {
  const reacted = await call(`/api/v1/channels/${channel}/messages/${history[0]!.id}/reactions`, {
    body: { emoji: "❤️", active: true },
    cookie: guest.cookie,
  });
  expect(reacted.response.status, 200, "reaction");
}
const downloaded = await transfer(storedFile.id, secondGuest.cookie);
expect(downloaded.response.status, 200, "download");
assert(downloaded.bytes.equals(document), "The downloaded file differs");
const part = await transfer(storedFile.id, secondGuest.cookie, { range: "bytes=7-" });
expect(part.response.status, 206, "resumed download");
assert(part.bytes.equals(document.subarray(7)), "The resumed download differs");
expect((await transfer(storedFile.id, "")).response.status, 403, "download without access");
const unsent = await upload("unsent.txt", document, firstGuest.cookie);
expect(
  (await call(`/api/v1/attachments/${unsent.id}/delete`, { body: {}, cookie: firstGuest.cookie }))
    .response.status,
  200,
  "discard an unsent file",
);
for (const [file, status] of [
  [storedFile, 200],
  [unsent, 410],
] as const) {
  const head = await fetch(base + `/api/v1/attachments/${file.id}/content`, {
    method: "HEAD",
    headers: { Origin: base, Cookie: firstGuest.cookie },
  });
  expect(head.status, status, "check attachment availability without downloading");
}
const storagePath = "/api/v1/attachment-storage";
expect(
  (await call(storagePath, { cookie: firstGuest.cookie })).response.status,
  403,
  "guest cannot read storage use",
);
const readStorage = async () =>
  (await call<Schemas["AttachmentStorage"]>(storagePath, { token })).data;
const sentBytes = storedFile.size + storedPicture.size;
let storage = await readStorage();
// A discarded file takes space until the background cleanup removes its content.
for (let attempt = 0; attempt < 40 && storage.usedBytes !== sentBytes; attempt++) {
  await new Promise((resolve) => setTimeout(resolve, 250));
  storage = await readStorage();
}
expect(storage.usedBytes, sentBytes, "storage use counts only the sent files");
expect(
  (await call(storagePath, { body: { limitBytes: storage.usedBytes }, token })).response.status,
  200,
  "owner limits storage",
);
const full = await call<Schemas["Error"]>("/api/v1/attachments", {
  body: { name: "late.txt", size: 1 },
  cookie: firstGuest.cookie,
});
expect(full.data.code, "storage_full", "full storage refuses a file");
expect(
  (await call(storagePath, { body: { limitBytes: storage.limitBytes }, token })).response.status,
  200,
  "owner restores the limit",
);
console.info(
  "PASS: private uploads, shared and resumed downloads, discarded files and the storage limit.",
);
const unreadChannels = async (cookie: string) =>
  (await call<Schemas["Me"]>("/api/v1/me", { cookie })).data.unread;
assert.deepEqual(await unreadChannels(firstGuest.cookie), [], "own message stays read");
assert.deepEqual(await unreadChannels(secondGuest.cookie), [channel], "unread for others");
expect(
  (
    await call(`/api/v1/channels/${channel}/read`, {
      body: { sequence: history[0]!.sequence },
      cookie: secondGuest.cookie,
    })
  ).response.status,
  200,
  "mark channel read",
);
assert.deepEqual(await unreadChannels(secondGuest.cookie), [], "read position");
const poll = await call<Schemas["Message"]>(`/api/v1/channels/${channel}/polls`, {
  body: { requestId: randomUUID(), question: "Where?", options: ["Da Grasso", "Pizza Hut"] },
  cookie: firstGuest.cookie,
});
expect(poll.response.status, 200, "poll");
const pollPath = `/api/v1/channels/${channel}/messages/${poll.data.id}`;
for (const guest of [secondGuest, firstGuest]) {
  const voted = await call<Schemas["VoteSaved"]>(`${pollPath}/votes`, {
    body: { option: 1, active: true },
    cookie: guest.cookie,
  });
  expect(voted.response.status, 200, "vote");
  assert(voted.data.revision > poll.data.revision);
}
expect(
  (await call(`${pollPath}/close`, { body: {}, cookie: firstGuest.cookie })).response.status,
  200,
  "close poll",
);
const lateVote = await call<Schemas["Error"]>(`${pollPath}/votes`, {
  body: { option: 0, active: true },
  cookie: secondGuest.cookie,
});
expect(lateVote.response.status, 409, "vote after closing");
expect(lateVote.data.code, "poll_closed", "vote after closing code");
expect(
  (await call<Schemas["Me"]>("/api/v1/me", { cookie: firstGuest.cookie })).data.participant.id,
  firstGuest.id,
  "identity persistence",
);
const provision = "/api/v1/moderators";
const moderatorCredentials = { username: "smokemod", password: randomBytes(24).toString("hex") };
expect(
  (await call(provision, { body: moderatorCredentials, cookie: firstGuest.cookie })).response
    .status,
  403,
  "guest cannot provision",
);
expect(
  (await call(provision, { body: moderatorCredentials, token })).response.status,
  200,
  "owner provisioned moderator",
);
expect(
  (await call(provision, { body: moderatorCredentials, token })).response.status,
  200,
  "provision retry",
);
expect(
  (await call(provision, { body: { ...moderatorCredentials, password }, token })).response.status,
  409,
  "conflicting credentials",
);
expect(
  (await call(provision, { body: { username: setup.username, password }, token })).response.status,
  409,
  "owner account cannot be rebound",
);
const attemptSignIn = async (credentials: Schemas["ModeratorInput"]) => {
  // AUTH allows three sign-ins per ten seconds from one address.
  for (let attempt = 0; ; attempt++) {
    const login = await call("/api/auth/sign-in/username", { body: credentials });
    if (login.response.status !== 429 || attempt === 2) return login;
    const wait = Number(login.response.headers.get("X-Retry-After")) || 10;
    await new Promise((done) => setTimeout(done, wait * 1000));
  }
};
const signIn = async (credentials: Schemas["ModeratorInput"]) => {
  const login = await attemptSignIn(credentials);
  expect(login.response.status, 200, `login of ${credentials.username}`);
  const cookie = login.response.headers
    .getSetCookie()
    .map((c) => c.split(";")[0])
    .join("; ");
  return (await call<{ token: string }>("/api/auth/token", { cookie })).data.token;
};
let modToken = await signIn(moderatorCredentials);
const mod = (await call<Schemas["Me"]>("/api/v1/me", { token: modToken })).data.participant;
expect(mod.role, "moderator", "moderator binding");
const moderate = (id: string, body: Schemas["ModerationAction"], authToken: string) =>
  call(`/api/v1/participants/${id}/moderate`, { body, token: authToken });
expect(
  (await moderate(me.participant.id, { action: "kick" }, modToken)).response.status,
  403,
  "moderator protection of owner",
);
const resetPath = `/api/v1/participants/${mod.id}/password`;
const changedPassword = randomBytes(24).toString("hex");
expect(
  (await call(resetPath, { body: { password: changedPassword }, token: modToken })).response.status,
  403,
  "moderator cannot reset a password",
);
expect(
  (await call(resetPath, { body: { password: changedPassword }, token })).response.status,
  200,
  "owner reset a moderator password",
);
expect(
  (await call("/api/v1/me", { token: modToken })).response.status,
  403,
  "a password reset ends open sessions",
);
expect(
  (await attemptSignIn(moderatorCredentials)).response.status,
  401,
  "former moderator password",
);
modToken = await signIn({ ...moderatorCredentials, password: changedPassword });
const eligible = { username: "smokerolecandidate", password };
expect(
  (await call(provision, { body: eligible, token })).response.status,
  200,
  "provision role candidate",
);
const candidateToken = await signIn(eligible);
const candidate = (await call<Schemas["Me"]>("/api/v1/me", { token: candidateToken })).data
  .participant;
expect(
  (await moderate(candidate.id, { action: "revoke_moderator" }, token)).response.status,
  200,
  "prepare eligible registered member",
);
expect(
  (await moderate(candidate.id, { action: "grant_moderator" }, modToken)).response.status,
  403,
  "moderator cannot promote an eligible registered member",
);
expect(
  (await moderate(candidate.id, { action: "grant_moderator" }, token)).response.status,
  200,
  "owner can promote the same eligible registered member",
);
expect(
  (await call("/api/v1/participants", { cookie: firstGuest.cookie })).response.status,
  403,
  "guest cannot list members",
);
expect(
  (await call("/api/v1/moderation/audit", { cookie: firstGuest.cookie })).response.status,
  403,
  "guest cannot read audit",
);
// Node's WebSocket supports request headers for a non-browser smoke probe.
const NodeWebSocket = WebSocket as typeof WebSocket & {
  new (url: string, options: { protocols: string[]; headers: HeadersInit }): WebSocket;
};
const voiceChannel = me.channels.find((item) => item.kind === "voice");
assert(voiceChannel, "Default voice channel is required");
const voice = await call<Schemas["VoiceGrant"]>("/api/v1/voice/grant", {
  body: { channelId: voiceChannel.id },
  token,
});
expect(voice.response.status, 201, "voice grant");
const voiceUrl = new URL(voice.data.url + "/rtc");
voiceUrl.searchParams.set("access_token", voice.data.token);
voiceUrl.searchParams.set("protocol", "15");
const voiceSocket = new NodeWebSocket(voiceUrl.href, {
  protocols: [],
  headers: { Origin: base },
});
try {
  // Go uses the voice channel ID as the LiveKit room name in the grant.
  await waitForLiveKitJoin(voiceSocket, voiceChannel.id, voice.data.identity);
  const left = await call("/api/v1/voice/leave", {
    body: { identity: voice.data.identity },
    token,
  });
  expect(left.response.status, 200, "voice leave through LiveKit Room Service");
  console.info(
    "PASS: gated LiveKit signaling join and Room Service through the configured transport.",
  );
} finally {
  voiceSocket.close();
}
const guestVoice = await call<Schemas["VoiceGrant"]>("/api/v1/voice/grant", {
  body: { channelId: voiceChannel.id },
  cookie: secondGuest.cookie,
});
expect(guestVoice.response.status, 201, "guest voice grant");
expect(
  (
    await call(`/api/v1/participants/${secondGuest.id}/remove-from-voice`, {
      body: { channelId: voiceChannel.id, mediaIdentity: guestVoice.data.identity },
      token,
    })
  ).response.status,
  200,
  "owner removes a guest from voice",
);
// Event tickets expire after 10 seconds, so issue this one only when its socket opens.
const issued = await call<{ ticket: string }>("/api/v1/events/ticket", {
  body: {},
  token: modToken,
});
const moderatorSocket = new NodeWebSocket(base.replace(/^http/, "ws") + "/api/v1/events", {
  protocols: ["yapper.v1", `yapper.ticket.${issued.data.ticket}`],
  headers: { Origin: base },
});
try {
  await waitForEvent(moderatorSocket, "ready");
  const [, revoked] = await Promise.all([
    waitForEvent(moderatorSocket, "members.changed"),
    moderate(mod.id, { action: "revoke_moderator" }, token),
  ]);
  expect(revoked.response.status, 200, "revoke moderator");
  expect(
    (await call("/api/v1/participants", { token: modToken })).response.status,
    403,
    "old JWT lost privileges",
  );
  expect(
    (await call<Schemas["Me"]>("/api/v1/me", { token: modToken })).data.participant.role,
    "participant",
    "demoted account can still use its identity",
  );
  const [, restored] = await Promise.all([
    waitForEvent(moderatorSocket, "members.changed"),
    moderate(mod.id, { action: "grant_moderator" }, token),
  ]);
  expect(restored.response.status, 200, "restore moderator role");
} finally {
  moderatorSocket.close();
}
expect(
  (await moderate(secondGuest.id, { action: "mute" }, modToken)).response.status,
  200,
  "forced mute",
);
expect(
  (await call<Schemas["Me"]>("/api/v1/me", { cookie: secondGuest.cookie })).data.participant
    .micMuted,
  true,
  "moderation visible to target",
);
expect(
  (await moderate(secondGuest.id, { action: "unmute" }, modToken)).response.status,
  200,
  "lift forced mute",
);
const timelinePath = `/api/v1/channels/${channel}/timeline`;
const latest = (await call<Schemas["HistoryPage"]>(timelinePath, { cookie: firstGuest.cookie }))
  .data;
// The message with a file, and the poll.
expect(latest.messages.length, 2, "initial timeline");
const lifecycleInput = { requestId: randomUUID(), body: "Message lifecycle smoke" };
const draftMessage = (
  await call<Schemas["Message"]>(`/api/v1/channels/${channel}/messages`, {
    body: lifecycleInput,
    cookie: firstGuest.cookie,
  })
).data;
const mutation = `/api/v1/channels/${channel}/messages/${draftMessage.id}`;
const edit = { body: "Edited lifecycle smoke", bodyRevision: draftMessage.bodyRevision };
expect(
  (await call(`${mutation}/edit`, { body: edit, token: modToken })).response.status,
  403,
  "moderator cannot edit someone else's message",
);
expect(
  (await call(`${mutation}/edit`, { body: edit, cookie: firstGuest.cookie })).response.status,
  200,
  "author edit",
);
const changesPath = `/api/v1/channels/${channel}/messages/changes?after=${latest.revision}`;
const updates = (await call<Schemas["MessageChanges"]>(changesPath, { cookie: secondGuest.cookie }))
  .data.changes;
expect(updates.at(-1)?.message?.body, edit.body, "edited message reconciles");
const retry = (
  await call<Schemas["Message"]>(`/api/v1/channels/${channel}/messages`, {
    body: lifecycleInput,
    cookie: firstGuest.cookie,
  })
).data;
expect(retry.id, draftMessage.id, "retry after edit keeps identifier");
expect(
  (await call(`${mutation}/delete`, { body: {}, token: modToken })).response.status,
  200,
  "moderator deletion",
);
const deletions = (
  await call<Schemas["MessageChanges"]>(changesPath, { cookie: secondGuest.cookie })
).data.changes;
expect(deletions.at(-1)?.message, null, "reconcile deletion without body");
expect(
  (
    await call(`/api/v1/channels/${channel}/messages`, {
      body: lifecycleInput,
      cookie: firstGuest.cookie,
    })
  ).response.status,
  410,
  "deleted send retry",
);
expect(
  (await call<Schemas["HistoryPage"]>(timelinePath, { cookie: firstGuest.cookie })).data.messages
    .length,
  2,
  "deleted body absent from history",
);
expect(
  (await call("/api/v1/message-retention", { body: { days: 30 }, token: modToken })).response
    .status,
  403,
  "moderator cannot set retention",
);
expect(
  (
    await call<Schemas["MessageRetention"]>("/api/v1/message-retention", {
      body: { days: 30 },
      token,
    })
  ).data.days,
  30,
  "set retention",
);
expect(
  (
    await call<Schemas["MessageRetention"]>("/api/v1/message-retention", {
      body: { days: 0 },
      token,
    })
  ).data.days,
  0,
  "disable retention",
);
expect(
  (await call<Schemas["MessageRetention"]>("/api/v1/message-retention", { token })).data.days,
  0,
  "read retention",
);
console.info(
  "PASS: timeline, send retry after edit, owner retention and moderator deletion with durable reconciliation.",
);
const listMembers = (await call<Schemas["MemberPage"]>("/api/v1/participants", { token: modToken }))
  .data;
assert(listMembers.members.some((member) => member.id === secondGuest.id && member.canBlockIp));
expect(
  (await moderate(secondGuest.id, { action: "ban", blockIp: true }, modToken)).response.status,
  200,
  "ban with IP",
);
expect(
  (
    await call<Schemas["Error"]>("/api/v1/me", {
      cookie: firstGuest.cookie,
      clientIpHeader: "192.0.2.19",
    })
  ).data.code,
  "ip_blocked",
  "Caddy overwrites untrusted IP header and denies other guests at the same IP",
);
expect(
  (
    await call<Schemas["Error"]>("/api/v1/guests", {
      body: { nickname: "Fresh guest", invitation: "unused" },
      clientIpHeader: "192.0.2.19",
    })
  ).data.code,
  "ip_blocked",
  "IP block also denies fresh identities",
);
expect(
  (await call("/api/v1/me", { token: modToken })).response.status,
  200,
  "IP block does not disable signed-in staff",
);
const audit = (await call<Schemas["ModerationAudit"]>("/api/v1/moderation/audit", { token })).data
  .events;
assert(
  audit.some(
    (event) =>
      event.action === "ban" &&
      event.targetId === secondGuest.id &&
      event.actorId === mod.id &&
      event.ipBlocked,
  ),
);
expect(
  audit.filter((event) => event.action === "provision_moderator").length,
  2,
  "provision audit deduplication",
);
expect(
  (await moderate(secondGuest.id, { action: "unban" }, modToken)).response.status,
  200,
  "lift ban and associated address block",
);
expect(
  (await call("/api/v1/me", { cookie: firstGuest.cookie })).response.status,
  200,
  "shared address restored",
);
expect(
  (await call(`/api/v1/participants/${secondGuest.id}/ban`, { body: {}, token })).response.status,
  200,
  "legacy identity ban",
);
expect(
  (
    await call(`/api/v1/channels/${channel}/messages`, {
      body: { requestId: randomUUID(), body: "denied" },
      cookie: secondGuest.cookie,
    })
  ).response.status,
  403,
  "banned write",
);
expect(
  (
    await call<Schemas["Error"]>("/api/v1/guests", {
      body: { nickname: "Retry" },
      cookie: secondGuest.cookie,
    })
  ).data.code,
  "participant_banned",
  "banned cookie cannot be replaced",
);
console.info(
  "PASS: moderator provisioning, role changes with an existing token, mute/unmute, identity/IP moderation, and audit.",
);
expect(
  (await call("/api/auth/sign-out", { body: {}, cookie: ownerCookie })).response.status,
  200,
  "logout",
);
expect((await call("/api/v1/me", { token })).response.status, 403, "revoked session JWT");
expect(
  (await call("/internal/session-check", { body: {} })).response.status,
  404,
  "private auth ingress",
);
await writeFile(
  ".tmp/container-smoke-state.json",
  JSON.stringify({ channel, guest: firstGuest, file: storedFile.id }),
  {
    mode: 0o600,
  },
);
if (process.argv.includes("--verify-internal-tls")) {
  verifyInternalTls();
}
const coverage = contractCoverage();
assert.deepEqual(coverage.missing, [], "Every API operation needs a checked success");
console.info(`PASS: ${coverage.checked} API operations match the contract.`);
console.info(
  "PASS: complete container setup/login, two guest identities, invitations, shared durable chat, concurrent retry deduplication, ban, revoked JWT and private ingress.",
);
