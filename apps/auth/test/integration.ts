import { randomBytes } from "node:crypto";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { Pool } from "pg";
import { getMigrations } from "better-auth/db/migration";
import { createAuth } from "../src/auth";
import { createApp } from "../src/app";
import { readConfig } from "../src/config";
import { createPool, removeExpiredSessions } from "../src/database";
import { internalHandler, migrateInternal } from "../src/internal";

const config = readConfig(process.env);
const rootDatabase = new Pool({ connectionString: config.databaseURL });
const schema = `test_${randomBytes(8).toString("hex")}`;
await rootDatabase.query(`CREATE SCHEMA ${schema}`);
const applicationName = `yapper-${schema}`;
const database = createPool({
  connectionString: config.databaseURL,
  options: `-c search_path=${schema}`,
  application_name: applicationName,
  max: 2,
});
const internalSecret = randomBytes(32).toString("hex");
const auth = createAuth(config, database);
const directory = await mkdtemp(join(tmpdir(), "yapper-auth-test-"));
let app: ReturnType<typeof createApp> | undefined;
let accountId: string | undefined;
try {
  const migrations = await getMigrations(auth.options);
  await migrations.runMigrations();
  await migrateInternal(database);
  await database.query(`
    INSERT INTO jwks (id, "publicKey", "privateKey", "createdAt", "expiresAt")
    SELECT 'expired-test-key-' || n, '{}', '{}', now() - interval '60 days',
           now() - interval '30 days'
    FROM generate_series(1, 100) n
  `);
  const name = `probe${randomBytes(6).toString("hex")}`;
  const password = randomBytes(24).toString("hex");
  const account = await auth.api.signUpEmail({
    body: { name, username: name, email: `${name}@example.invalid`, password },
  });
  accountId = account.user.id;
  app = createApp(auth, internalHandler(auth, database, internalSecret)).listen({
    port: 0,
    hostname: "127.0.0.1",
  });
  const address = `http://127.0.0.1:${app.server?.port}`;
  const closed = await fetch(`${address}/api/auth/sign-up/email`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: config.baseURL },
    body: JSON.stringify({ name, email: "blocked@example.invalid", password }),
  });
  if (closed.status !== 403) throw new Error(`Public signup returned ${closed.status}`);
  const emailSignIn = await fetch(`${address}/api/auth/sign-in/email`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: config.baseURL },
    body: JSON.stringify({ email: `${name}@example.invalid`, password }),
  });
  if (emailSignIn.status !== 403) throw new Error(`E-mail sign-in returned ${emailSignIn.status}`);
  const signIn = await fetch(`${address}/api/auth/sign-in/username`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: config.baseURL },
    body: JSON.stringify({ username: name, password }),
  });
  if (!signIn.ok) throw new Error(`Login failed (${signIn.status})`);
  const cookies = signIn.headers
    .getSetCookie()
    .map((cookie) => cookie.split(";")[0])
    .join("; ");
  if (!cookies) throw new Error("Login did not issue a session cookie");
  const issueToken = async () => {
    const response = await fetch(`${address}/api/auth/token`, {
      headers: { Cookie: cookies, Origin: config.baseURL },
    });
    if (!response.ok) throw new Error(`Token issuance failed (${response.status})`);
    return ((await response.json()) as { token: string }).token;
  };
  const publishedKeyIDs = async () => {
    const response = await fetch(`${address}/api/auth/jwks`);
    if (!response.ok) throw new Error(`JWKS failed (${response.status})`);
    const { keys } = (await response.json()) as { keys: { kid: string }[] };
    return keys.map(({ kid }) => kid);
  };
  const tokenKeyID = (token: string) =>
    (JSON.parse(Buffer.from(token.split(".")[0]!, "base64url").toString()) as { kid: string }).kid;
  const tokens = await Promise.all(Array.from({ length: 20 }, issueToken));
  const [token] = tokens;
  if (!token) throw new Error("Token issuance returned no token");
  const kid = tokenKeyID(token);
  const keys = await publishedKeyIDs();
  if (keys.length !== 1 || keys[0] !== kid) {
    throw new Error("JWKS did not publish the active token key after 100 expired rows");
  }
  if (tokens.some((value) => tokenKeyID(value) !== kid)) {
    throw new Error("Concurrent first issuance used multiple signing keys");
  }
  const tokenFile = join(directory, "token");
  await writeFile(tokenFile, token, { mode: 0o600 });
  const child = Bun.spawn(
    ["go", "test", "./internal/identity", "-run", "TestExternalAuth", "-count=1", "-v"],
    {
      cwd: new URL("../../../server", import.meta.url).pathname,
      env: {
        ...process.env,
        AUTH_TEST_TOKEN_FILE: tokenFile,
        AUTH_TEST_ISSUER: config.baseURL,
        AUTH_TEST_JWKS: `${address}/api/auth/jwks`,
        AUTH_TEST_SUBJECT: accountId,
      },
      stdout: "inherit",
      stderr: "inherit",
    },
  );
  if ((await child.exited) !== 0) throw new Error("Go rejected the Better Auth JWT");
  await database.query(`UPDATE jwks SET "expiresAt" = now() - interval '5 seconds' WHERE id = $1`, [
    kid,
  ]);
  const rotated = tokenKeyID(await issueToken());
  const overlap = await publishedKeyIDs();
  if (
    rotated === kid ||
    overlap.length !== 2 ||
    !overlap.includes(kid) ||
    !overlap.includes(rotated)
  ) {
    throw new Error("The JWKS did not preserve both signing keys during rotation");
  }
  await database.query(
    `UPDATE jwks SET "expiresAt" = now() - interval '11 minutes' WHERE id = $1`,
    [kid],
  );
  const retired = await publishedKeyIDs();
  if (retired.length !== 1 || retired[0] !== rotated) {
    throw new Error("The JWKS kept a key past its grace period");
  }
  const payload = JSON.parse(Buffer.from(token.split(".")[1]!, "base64url").toString()) as {
    sid: string;
    sub: string;
  };
  const sessionCheck = () =>
    fetch(`${address}/internal/session-check`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${internalSecret}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ sessionId: payload.sid, subject: payload.sub }),
    });
  if (!((await (await sessionCheck()).json()) as { active: boolean }).active)
    throw new Error("Active session rejected");
  const provision = (username: string, password: string) =>
    fetch(`${address}/internal/moderators`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${internalSecret}`,
        "Content-Type": "application/json",
      },
      body: JSON.stringify({ username, password }),
      signal: AbortSignal.timeout(5000),
    });
  if ((await provision("invalid", "é".repeat(6))).status !== 400)
    throw new Error("Provision accepted an under-length Unicode password");
  const unicodeUsername = "unicode_" + "a".repeat(24);
  const unicodePassword = "🔒".repeat(128);
  const lock = await rootDatabase.connect();
  await lock.query("BEGIN");
  await lock.query("SELECT pg_advisory_xact_lock(743211)");
  const primary = provision(unicodeUsername, unicodePassword);
  try {
    const deadline = Date.now() + 2000;
    for (;;) {
      const waiting = await rootDatabase.query(
        "SELECT 1 FROM pg_locks WHERE locktype='advisory' AND NOT granted AND objid=743211",
      );
      if (waiting.rowCount) break;
      if (Date.now() >= deadline)
        throw new Error("The provisioning request did not reach the lock");
      await new Promise((resolve) => setTimeout(resolve, 15));
    }
    const concurrent = Promise.all(
      Array.from({ length: 12 }, (_, index) => provision("parallel_" + index, password)),
    );
    const activity = await sessionCheck();
    if (!activity.ok || !((await activity.json()) as { active: boolean }).active)
      throw new Error("Provisioning stalled active-session checks");
    if ((await concurrent).some((response) => response.status !== 503))
      throw new Error("Concurrent provisioning was not rejected while the slot was busy");
  } finally {
    await lock.query("ROLLBACK");
    lock.release();
    await primary;
  }
  if (!(await primary).ok) throw new Error("Unicode provision failed after releasing the lock");
  const unicodeLogin = await fetch(`${address}/api/auth/sign-in/username`, {
    method: "POST",
    headers: { "Content-Type": "application/json", Origin: config.baseURL },
    body: JSON.stringify({
      username: unicodeUsername,
      password: unicodePassword,
    }),
  });
  if (!unicodeLogin.ok) throw new Error("Login rejected valid Unicode credentials");
  const { subject: resetSubject } = (await (
    await provision(unicodeUsername, unicodePassword)
  ).json()) as { subject: string };
  const resetPassword = (subject: string, value: string) =>
    fetch(`${address}/internal/password`, {
      method: "POST",
      headers: { Authorization: `Bearer ${internalSecret}`, "Content-Type": "application/json" },
      body: JSON.stringify({ subject, password: value }),
    });
  const replacement = randomBytes(24).toString("hex");
  if ((await resetPassword(resetSubject, "short")).status !== 400)
    throw new Error("Password reset accepted a short password");
  if ((await resetPassword("missing", replacement)).status !== 404)
    throw new Error("Password reset accepted an unknown account");
  await database.query("INSERT INTO yapper_bootstrap (subject) VALUES ($1)", [accountId]);
  if ((await resetPassword(accountId, replacement)).status !== 404)
    throw new Error("Password reset replaced the owner credential");
  await database.query("DELETE FROM yapper_bootstrap");
  const reset = await resetPassword(resetSubject, replacement);
  if (!reset.ok || ((await reset.json()) as { revokedSessions: number }).revokedSessions !== 1)
    throw new Error("Password reset did not end the open session");
  const loginStatus = async (value: string) =>
    (
      await fetch(`${address}/api/auth/sign-in/username`, {
        method: "POST",
        headers: { "Content-Type": "application/json", Origin: config.baseURL },
        body: JSON.stringify({ username: unicodeUsername, password: value }),
      })
    ).status;
  if ((await loginStatus(unicodePassword)) !== 401 || (await loginStatus(replacement)) !== 200)
    throw new Error("Password reset did not replace the credential");
  const signInFrom = (address_: string, value: string) =>
    fetch(`${address}/api/auth/sign-in/username`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        Origin: config.baseURL,
        "X-Forwarded-For": address_,
      },
      body: JSON.stringify({ username: unicodeUsername, password: value }),
    });
  const cookieOf = (response: Response) =>
    response.headers
      .getSetCookie()
      .map((cookie) => cookie.split(";")[0])
      .join("; ");
  const accountCall = (path: string, cookie: string, body: object, origin = config.baseURL) =>
    fetch(`${address}/api/auth/${path}`, {
      method: "POST",
      headers: { "Content-Type": "application/json", Origin: origin, Cookie: cookie },
      body: JSON.stringify(body),
    });
  const alive = async (cookie: string) =>
    (await fetch(`${address}/api/auth/token`, { headers: { Cookie: cookie } })).ok;
  const [own, other] = await Promise.all(
    ["192.0.2.1", "192.0.2.2"].map(async (from) => cookieOf(await signInFrom(from, replacement))),
  );
  const chosen = "🔑".repeat(12);
  for (const [body, status] of [
    [{ currentPassword: "not the password", newPassword: chosen }, 400],
    [{ currentPassword: replacement, newPassword: "short" }, 400],
  ] as const) {
    const refused = await accountCall("account/password", own!, body);
    if (refused.status !== status) throw new Error(`Password change returned ${refused.status}`);
  }
  const change = { currentPassword: replacement, newPassword: chosen };
  if ((await accountCall("account/password", "", change)).status !== 401)
    throw new Error("Password change accepted a request without a session");
  if ((await accountCall("account/password", own!, change, "https://evil.invalid")).status !== 403)
    throw new Error("Password change accepted a foreign origin");
  if (!(await alive(other!))) throw new Error("A refused password change ended a session");
  if (!(await accountCall("account/password", own!, change)).ok)
    throw new Error("Password change failed");
  if (!(await alive(own!)) || (await alive(other!)))
    throw new Error("Password change must end the other sessions only");
  if ((await loginStatus(replacement)) !== 401 || (await loginStatus(chosen)) !== 200)
    throw new Error("Password change did not replace the credential");
  if (!(await accountCall("revoke-sessions", own!, {})).ok || (await alive(own!)))
    throw new Error("Signing out everywhere kept a session");
  const open = await database.query('SELECT 1 FROM "session" WHERE "userId" = $1', [resetSubject]);
  if (open.rowCount) throw new Error("Signing out everywhere left sessions behind");
  console.info("PASS: password change keeps one session; signing out everywhere ends all.");
  const guesses: number[] = [];
  for (let attempt = 0; attempt < 11; attempt++)
    guesses.push((await signInFrom("192.0.2.3", "a wrong password")).status);
  if (guesses.join() !== [...Array<number>(10).fill(401), 429].join())
    throw new Error(`Guessing from one address returned ${guesses.join()}`);
  if ((await signInFrom("192.0.2.3", chosen)).status !== 429)
    throw new Error("The account limit let another guess through");
  const elsewhere = await signInFrom("192.0.2.4", chosen);
  if (!elsewhere.ok) throw new Error("One address blocked the account for everyone");
  await database.query(
    `UPDATE "session" SET "expiresAt" = now() - interval '1 second' WHERE "userId" = $1`,
    [resetSubject],
  );
  await removeExpiredSessions(database);
  const left = await database.query<{ userId: string }>('SELECT "userId" FROM "session"');
  if (left.rowCount !== 1 || left.rows[0]!.userId !== accountId)
    throw new Error("Cleanup must remove expired sessions only");
  console.info("PASS: password guesses are limited per account; expired sessions are removed.");
  console.info("PASS: moderator password reset revokes sessions and never touches the owner.");
  console.info(
    "PASS: bounded concurrent provisioning, live session checks and Unicode credentials.",
  );
  // PostgreSQL closes every connection when it restarts: idle ones and one in use.
  const held = await database.connect();
  await Promise.all([held.query("BEGIN"), sessionCheck()]);
  const closedConnections = await rootDatabase.query(
    "SELECT pg_terminate_backend(pid) FROM pg_stat_activity WHERE application_name = $1",
    [applicationName],
  );
  if (closedConnections.rowCount !== 2)
    throw new Error("Expected one idle and one used connection");
  await new Promise((resolve) => setTimeout(resolve, 200));
  if (
    await held.query("SELECT 1").then(
      () => true,
      () => false,
    )
  )
    throw new Error("A closed connection still accepted a query");
  held.release();
  const afterRestart = await sessionCheck();
  if (!afterRestart.ok || !((await afterRestart.json()) as { active: boolean }).active)
    throw new Error("AUTH did not recover after PostgreSQL closed its connections");
  console.info("PASS: AUTH survives PostgreSQL closing idle and used connections.");
  const deniedInternal = await fetch(`${address}/internal/session-check`, {
    method: "POST",
  });
  if (deniedInternal.status !== 401) throw new Error("Unauthenticated internal request accepted");
  const signOut = await fetch(`${address}/api/auth/sign-out`, {
    method: "POST",
    headers: {
      Cookie: cookies,
      Origin: config.baseURL,
      "Content-Type": "application/json",
    },
    body: "{}",
  });
  if (!signOut.ok) throw new Error("Logout failed");
  const revoked = await fetch(`${address}/api/auth/token`, {
    headers: { Cookie: cookies, Origin: config.baseURL },
  });
  if (revoked.ok) throw new Error("Logged-out session still issues tokens");
  if (((await (await sessionCheck()).json()) as { active: boolean }).active)
    throw new Error("Revoked session accepted by current-session check");
  console.info(
    "PASS: PostgreSQL migrations, closed public signup, username login, real JWT/JWKS accepted by Go, logout prevents token renewal.",
  );
  console.info("PASS: internal current-session validation denies logged-out sessions.");
} finally {
  if (app) await app.stop();
  if (accountId) await database.query('DELETE FROM "user" WHERE id = $1', [accountId]);
  await database.end();
  await rootDatabase.query(`DROP SCHEMA ${schema} CASCADE`);
  await rootDatabase.end();
  await rm(directory, { recursive: true, force: true });
}
