/**
 * Fails when an installed package's licence is not one the app may depend on: `pnpm check-licenses`.
 * What is shipped in the window must be permissive; the tools that build and test it may also be
 * MPL-2.0. The lists are in src/lib/licenses.ts. The crates are checked by cargo-deny
 * (src-tauri/deny.toml).
 */
import { execFileSync } from "node:child_process";
import { PERMISSIVE, permitted, TOOLS_ONLY } from "../src/lib/licenses.ts";

type Listed = Record<string, { name: string; versions: string[] }[]>;

function listed(...flags: string[]): Listed {
  const out = execFileSync("pnpm", ["licenses", "list", "--json", ...flags], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  });
  return JSON.parse(out) as Listed;
}

function refused(list: Listed, allowed: readonly string[]): string[] {
  return Object.entries(list)
    .filter(([licence]) => !permitted(licence, allowed))
    .flatMap(([licence, packages]) =>
      packages.map((p) => `${p.name} ${p.versions.join(", ")}: ${licence}`),
    );
}

const shipped = listed("--prod");
const everything = listed();
const problems = [
  ...refused(shipped, PERMISSIVE).map((line) => `shipped: ${line}`),
  ...refused(everything, [...PERMISSIVE, ...TOOLS_ONLY]).map((line) => `installed: ${line}`),
];

const count = (list: Listed) =>
  Object.values(list).reduce((sum, packages) => sum + packages.length, 0);
if (count(shipped) === 0 || count(everything) === 0) {
  console.error("licenses: pnpm listed no packages; run pnpm install first");
  process.exit(1);
}
if (problems.length > 0) {
  console.error("licenses: not allowed (see src/lib/licenses.ts):");
  for (const line of problems) console.error(`  ${line}`);
  process.exit(1);
}
console.log(
  `licenses: ${count(everything)} packages, ${count(shipped)} of them shipped, all allowed (${Object.keys(everything).sort().join("; ")})`,
);
