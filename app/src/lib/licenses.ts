/**
 * Whether a package's licence is one the app may depend on. Used by scripts/check-licenses.ts,
 * which reads what pnpm reports for the installed packages.
 */

/**
 * Permissive licences: what may be shipped inside an MIT app. OFL-1.1 is the window's font
 * (@fontsource/bitter): it may be bundled with any program, and covers only the font.
 */
export const PERMISSIVE: readonly string[] = [
  "MIT",
  "Apache-2.0",
  "ISC",
  "BSD-3-Clause",
  "BlueOak-1.0.0",
  "OFL-1.1",
];

/**
 * Also allowed for the tools that build and test the app, which are not shipped: MPL-2.0 is
 * copyleft file by file, and asks nothing of a program that only runs the tool.
 */
export const TOOLS_ONLY: readonly string[] = ["MPL-2.0"];

/**
 * True when an SPDX expression can be met from the allowed licences alone: one alternative of an
 * `OR`, every part of an `AND`. Anything it does not understand (brackets, `WITH`, "SEE LICENSE
 * IN", "Unknown") is refused, so a person looks at it.
 */
export function permitted(expression: string, allowed: readonly string[]): boolean {
  return expression
    .split(/\s+OR\s+/)
    .some((alternative) => alternative.split(/\s+AND\s+/).every((part) => allowed.includes(part)));
}
