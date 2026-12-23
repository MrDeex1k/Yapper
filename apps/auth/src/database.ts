import { Pool, type PoolClient, type PoolConfig } from "pg";

/** Creates a pool that survives PostgreSQL closing its connections. */
export function createPool(config: PoolConfig) {
  const pool = new Pool({ connectionTimeoutMillis: 3000, ...config });
  // An "error" event without a listener ends the process. The pool replaces a
  // closed connection by itself, so only the fact and its code are logged.
  pool.on("error", (error) => logConnectionLoss(error));
  // The pool stops listening while a connection is checked out. The query in
  // progress still rejects, so the caller learns about the loss.
  pool.on("connect", (connection) => connection.on("error", () => undefined));
  return pool;
}

function logConnectionLoss(error: Error & { code?: string }) {
  console.error(`PostgreSQL connection lost (${error.code ?? "closed"})`);
}

/** Better Auth removes an expired session only when its cookie comes back. */
export async function removeExpiredSessions(database: Pool) {
  await database.query('DELETE FROM "session" WHERE "expiresAt" < now()');
}

/** Ends a failed transaction and keeps the original failure when the connection is gone. */
export async function rollback(connection: PoolClient) {
  await connection.query("ROLLBACK").catch(() => undefined);
}
