import {
  existsSync,
  mkdtempSync,
  readFileSync,
  readlinkSync,
  renameSync,
  rmSync,
  rmdirSync,
  symlinkSync,
  writeFileSync,
} from "node:fs";
import { basename, join } from "node:path";

/** Both public file names follow one relative link inside the LiveKit bind mount. */
export function installTurnPair(directory: string, chain: string, key: string) {
  const pointer = ".yapper-turn-current";
  const current = join(directory, pointer);
  const names = ["fullchain.pem", "privkey.pem"];
  const stage = (pem: string, secret: string) => {
    const path = mkdtempSync(join(directory, ".yapper-turn-"));
    writeFileSync(join(path, "fullchain.pem"), pem, { mode: 0o600 });
    writeFileSync(join(path, "privkey.pem"), secret, { mode: 0o600 });
    return path;
  };
  // Migrate loose files without mixing the original key with the new certificate.
  if (!existsSync(current) && names.every((name) => existsSync(join(directory, name)))) {
    const previous = stage(
      readFileSync(join(directory, "fullchain.pem"), "utf8"),
      readFileSync(join(directory, "privkey.pem"), "utf8"),
    );
    symlinkSync(basename(previous), current);
  }
  const old = existsSync(current) ? readlinkSync(current) : undefined;
  const next = stage(chain, key);
  for (const name of names) {
    const link = join(next, name + ".link");
    symlinkSync(join(pointer, name), link);
    renameSync(link, join(directory, name));
  }
  const link = join(next, "current.link");
  symlinkSync(basename(next), link);
  renameSync(link, current);
  if (old && /^\.yapper-turn-[a-zA-Z0-9]{6}$/.test(old)) {
    for (const name of names) rmSync(join(directory, old, name), { force: true });
    rmdirSync(join(directory, old));
  }
}
