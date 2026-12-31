import { expect, test } from "vitest";
import { OUTCOME, sections } from "./report.ts";
import { REPORT } from "./scenes.ts";

test("the shell's findings are set out by port, in order", () => {
  const set = sections(REPORT.findings);
  expect(set.map(({ title, findings }) => [title, findings.length])).toEqual([
    ["The gate", 1],
    ["Port 8188", 1],
    ["Port 11434", 3],
  ]);
  expect(set.flatMap(({ findings }) => findings)).toEqual(REPORT.findings);
  // Every outcome the shell sends has a word here.
  for (const { outcome } of REPORT.findings) expect(OUTCOME[outcome]).toBeTypeOf("string");
  expect(sections([])).toEqual([]);
});
