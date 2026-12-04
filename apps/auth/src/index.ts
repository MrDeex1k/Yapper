import { constants } from "node:crypto";
import { Pool } from "pg";
import { createAuth } from "./auth";
import { createApp } from "./app";
import { readConfig } from "./config";
import { internalHandler } from "./internal";

const config = readConfig(process.env);
const certFile = process.env.AUTH_TLS_CERT_FILE;
const keyFile = process.env.AUTH_TLS_KEY_FILE;
if (Boolean(certFile) !== Boolean(keyFile))
  throw new Error("AUTH TLS requires a certificate and key");
const tls =
  certFile && keyFile
    ? {
        cert: Bun.file(certFile),
        key: Bun.file(keyFile),
        ecdhCurve: "X25519MLKEM768",
        secureOptions:
          constants.SSL_OP_NO_TLSv1 | constants.SSL_OP_NO_TLSv1_1 | constants.SSL_OP_NO_TLSv1_2,
      }
    : undefined;
const database = new Pool({
  connectionString: config.databaseURL,
  max: 10,
  connectionTimeoutMillis: 3000,
});
const auth = createAuth(config, database);
const internalSecret = process.env.AUTH_INTERNAL_SECRET ?? "";
if (internalSecret.length < 32) throw new Error("AUTH_INTERNAL_SECRET is required");
const app = createApp(auth, internalHandler(auth, database, internalSecret), () =>
  database.query("SELECT 1"),
).listen({
  port: config.port,
  hostname: process.env.AUTH_HOST ?? "127.0.0.1",
  maxRequestBodySize: 16384,
  tls,
});
console.info(`AUTH listening on port ${config.port}`);
let stopping = false;
async function shutdown() {
  if (stopping) return;
  stopping = true;
  await app.stop();
  await database.end();
}
process.on("SIGTERM", () => void shutdown());
process.on("SIGINT", () => void shutdown());
