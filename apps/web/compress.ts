import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { brotliCompressSync, constants } from "node:zlib";

// The best Brotli level is too slow for each response, so the image keeps its results.
const directory = join(import.meta.dirname, "dist", "assets");
for (const name of readdirSync(directory)) {
  if (!/\.(?:js|css|svg|json|wasm)$/.test(name)) continue;
  const content = readFileSync(join(directory, name));
  const compressed = brotliCompressSync(content, {
    params: {
      [constants.BROTLI_PARAM_SIZE_HINT]: content.length,
      [constants.BROTLI_PARAM_LGWIN]: constants.BROTLI_MAX_WINDOW_BITS,
    },
  });
  if (compressed.length < content.length) writeFileSync(join(directory, `${name}.br`), compressed);
}
