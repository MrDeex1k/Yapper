import type { BetterAuthPlugin } from "better-auth";
import {
  APIError,
  createAuthEndpoint,
  createAuthMiddleware,
  getIP,
  sensitiveSessionMiddleware,
} from "better-auth/api";
import type { Pool } from "pg";
import { AttemptLimit } from "./attempts";
import { rollback } from "./database";
import { validPassword } from "./password";

const attemptWindow = 15 * 60 * 1000;
// One address reaches its own limit long before the account limit, so a single
// attacker cannot keep the owner from signing in elsewhere.
const attemptsPerAddress = 10;
const attemptsPerAccount = 100;

/** Limits password guesses per account and lets the signed-in person change the password. */
export function accountSecurity(database: Pool) {
  const attempts = new AttemptLimit(attemptWindow);
  const limits = (username: string, address: string | null) => ({
    [username.toLowerCase()]: attemptsPerAccount,
    [`${username.toLowerCase()} ${address ?? ""}`]: attemptsPerAddress,
  });
  const take = (keys: Record<string, number>) => {
    if (!attempts.take(keys))
      throw new APIError("TOO_MANY_REQUESTS", { code: "try_later", message: "Too many attempts" });
  };
  const isSignIn = (context: { path?: string | undefined }) => context.path === "/sign-in/username";

  return {
    id: "yapper-account",
    hooks: {
      before: [
        {
          matcher: isSignIn,
          handler: createAuthMiddleware(async (ctx) => {
            const username: unknown = ctx.body?.username;
            // Better Auth refuses longer names itself.
            if (typeof username !== "string" || username.length > 32) return;
            take(limits(username, ctx.headers ? getIP(ctx.headers, ctx.context.options) : null));
          }),
        },
      ],
      after: [
        {
          matcher: isSignIn,
          handler: createAuthMiddleware(async (ctx) => {
            if (!ctx.context.newSession) return;
            attempts.forget(
              Object.keys(
                limits(
                  ctx.body.username,
                  ctx.headers ? getIP(ctx.headers, ctx.context.options) : null,
                ),
              ),
            );
          }),
        },
      ],
    },
    endpoints: {
      changeAccountPassword: createAuthEndpoint(
        "/account/password",
        {
          method: "POST",
          use: [sensitiveSessionMiddleware],
        },
        async (ctx) => {
          const { user, session } = ctx.context.session;
          const { currentPassword, newPassword } = (ctx.body ?? {}) as Record<string, unknown>;
          if (
            typeof currentPassword !== "string" ||
            currentPassword.length > 256 ||
            typeof newPassword !== "string" ||
            !validPassword(newPassword)
          )
            throw new APIError("BAD_REQUEST", { code: "invalid_password", message: "Invalid" });
          const keys = limits(
            (user as { username?: string }).username ?? user.id,
            ctx.headers ? getIP(ctx.headers, ctx.context.options) : null,
          );
          take(keys);
          const { password: hasher, internalAdapter } = ctx.context;
          const account = await internalAdapter.findCredentialAccount(user.id);
          const known = account?.password;
          if (!known || !(await hasher.verify({ hash: known, password: currentPassword })))
            throw new APIError("BAD_REQUEST", { code: "wrong_password", message: "Wrong" });
          attempts.forget(Object.keys(keys));
          const hash = await hasher.hash(newPassword);
          await replaceOwnPassword(database, user.id, session.id, known, hash);
          return ctx.json({ saved: true });
        },
      ),
    },
    rateLimit: [
      { pathMatcher: (path: string) => path === "/account/password", window: 60, max: 10 },
    ],
  } satisfies BetterAuthPlugin;
}

/** Keeps the session that made the change and ends every other one in the same transaction. */
async function replaceOwnPassword(
  database: Pool,
  subject: string,
  sessionId: string,
  known: string,
  hash: string,
) {
  const connection = await database.connect();
  try {
    await connection.query("BEGIN");
    await connection.query("SET LOCAL lock_timeout = '3s'");
    const updated = await connection.query(
      `UPDATE "account" SET password = $1, "updatedAt" = now()
       WHERE "providerId" = 'credential' AND "userId" = $2 AND password = $3`,
      [hash, subject, known],
    );
    // Someone replaced the password after it was verified.
    if (updated.rowCount !== 1)
      throw new APIError("BAD_REQUEST", { code: "wrong_password", message: "Wrong" });
    await connection.query('DELETE FROM "session" WHERE "userId" = $1 AND id <> $2', [
      subject,
      sessionId,
    ]);
    await connection.query("COMMIT");
  } catch (error) {
    await rollback(connection);
    throw error;
  } finally {
    connection.release();
  }
}
