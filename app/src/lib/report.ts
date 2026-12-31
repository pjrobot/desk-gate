/** The connection check's findings, set out for the window. Pure. */
import type { Finding } from "./protocol.ts";

export interface Section {
  title: string;
  findings: Finding[];
}

export const OUTCOME = { fine: "OK", note: "Note", problem: "Problem" } as const;

/** The gate, then each port, in the order they came. */
export function sections(findings: Finding[]): Section[] {
  const all: (Section & { port: number | null })[] = [];
  for (const finding of findings) {
    const { port } = finding;
    const last = all.at(-1);
    if (last?.port === port) last.findings.push(finding);
    else
      all.push({ port, title: port === null ? "The gate" : `Port ${port}`, findings: [finding] });
  }
  return all.map(({ title, findings }) => ({ title, findings }));
}
