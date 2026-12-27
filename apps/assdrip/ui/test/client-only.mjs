// From apps/assdrip/ui, after npm run build, run node test/client-only.mjs [dist].
// Inspect the actual client and worker graphs without writing another bundle.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { build, normalizePath } from "vite";

const root = fileURLToPath(new URL("../", import.meta.url));
const dist = resolve(process.argv[2] ?? join(root, "dist"));
const marker = "node_modules/client-only";
const locked = JSON.parse(readFileSync(join(root, "package-lock.json"), "utf8"));
const pkg = JSON.parse(readFileSync(join(root, marker, "package.json"), "utf8"));
assert.equal(locked.packages[marker].version, "0.0.1");
assert.equal(pkg.version, locked.packages[marker].version);
assert.deepEqual(pkg.exports["."], {
  "react-server": "./error.js",
  default: "./index.js",
});
assert.equal(readFileSync(join(root, marker, "index.js")).length, 0);

const isMarker = (id) => /(?:^|\/)client-only(?:[/?#]|$)/.test(normalizePath(id));
let found = 0;
const chunks = new Set();

function inspect(worker) {
  return {
    name: "check-client-only",
    configResolved(config) {
      assert.equal(config.mode, "production");
      assert(config.isProduction && !config.resolve.conditions.includes("react-server"));
    },
    generateBundle(_, bundle) {
      for (const id of this.getModuleIds()) {
        if (!isMarker(id)) continue;
        assert(!worker);
        assert.equal(normalizePath(relative(root, id)), marker + "/index.js");
        const info = this.getModuleInfo(id);
        assert.equal(info.code, "");
        assert(info.importers.some((path) => normalizePath(path).includes("/react-aria-components/")));
        found++;
      }
      for (const out of Object.values(bundle)) {
        if (out.type !== "chunk") continue;
        chunks.add(out.fileName);
        assert(out.moduleIds.length > 0);
        assert(!out.moduleIds.some(isMarker));
        assert(!Object.keys(out.modules).some(isMarker));
        assert(!out.imports.some(isMarker) && !out.dynamicImports.some(isMarker));
      }
    },
  };
}

const result = await build({
  root,
  logLevel: "error",
  build: { write: false },
  plugins: [inspect(false)],
  worker: { plugins: () => [inspect(true)] },
});
assert.equal(found, 1, "The expected marker import was not inspected exactly once");
const files = readdirSync(dist, { recursive: true, withFileTypes: true })
  .filter((entry) => entry.isFile())
  .map((entry) => normalizePath(relative(dist, join(entry.parentPath, entry.name))));
assert.deepEqual(files.sort(), result.output.map((out) => out.fileName).sort());
for (const out of result.output) {
  const name = out.fileName;
  const bytes = Buffer.from(out.type === "chunk" ? out.code : out.source);
  assert(bytes.equals(readFileSync(join(dist, name))), "Different production output " + name);
  if (name.endsWith(".js")) assert(chunks.has(name), "Uninspected script " + name);
}
console.log("client-only 0.0.1 resolved to empty index.js and was absent from all",
            chunks.size, "chunks.", files.length, "production files match.");
