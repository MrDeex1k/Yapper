import assert from "node:assert/strict";
import { mkdtempSync, readFileSync, readlinkSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { installTurnPair } from "./turn-pair.ts";

for (const existing of [false, true]) {
  test(
    `TURN rotation with existing files = ${existing}`,
    { skip: process.platform === "win32" },
    () => {
      const directory = mkdtempSync(join(tmpdir(), "turn-test-"));
      const chain = join(directory, "fullchain.pem");
      const key = join(directory, "privkey.pem");
      try {
        if (existing) {
          writeFileSync(chain, "old certificate");
          writeFileSync(key, "old key");
        }
        for (const version of ["first", "second"]) {
          installTurnPair(directory, version + " certificate", version + " key");
          assert.equal(readFileSync(chain, "utf8"), version + " certificate");
          assert.equal(readFileSync(key, "utf8"), version + " key");
          assert.equal(readlinkSync(chain), ".yapper-turn-current/fullchain.pem");
          assert.equal(readlinkSync(key), ".yapper-turn-current/privkey.pem");
        }
      } finally {
        rmSync(directory, { recursive: true, force: true });
      }
    },
  );
}
