import { useCallback, useEffect, useRef, useState } from "react";
import { backend } from "@/lib/backend.ts";
import { cx } from "@/lib/cx.ts";
import type { CheckReport, Finding } from "@/lib/protocol.ts";
import { OUTCOME, sections } from "@/lib/report.ts";
import { Button } from "./Button.tsx";

const TONE = { fine: "text-allowed", note: "text-muted", problem: "text-blocked" } as const;

/** What stands between a gated client and its answer. It looks when opened, and when asked. */
export function Check() {
  const [report, setReport] = useState<CheckReport | null>(null);
  const [looking, setLooking] = useState(false);
  const live = useRef(true);

  const look = useCallback(async () => {
    setLooking(true);
    const found = await backend
      .check()
      .catch((failure): CheckReport => ({ error: String(failure), findings: [] }));
    if (!live.current) return;
    setReport(found);
    setLooking(false);
  }, []);
  useEffect(() => {
    live.current = true;
    look();
    return () => {
      live.current = false;
    };
  }, [look]);

  return (
    <>
      <div className="flex items-center gap-3 px-0.5 pt-1">
        <p className="flex-1 text-xs text-muted">
          For when a client can't reach a service here. This looks from this machine only, and
          changes nothing.
        </p>
        <Button
          className="shrink-0 px-3"
          aria-disabled={looking}
          onClick={() => {
            if (!looking) look();
          }}
        >
          Check again
        </Button>
      </div>
      <div aria-live="polite" aria-busy={looking} className="flex flex-col gap-3">
        {!report && <p className="text-sm text-fg">Checking…</p>}
        {report?.error && <p className="break-words text-sm text-blocked">{report.error}</p>}
        {sections(report?.findings ?? []).map(({ title, findings }) => (
          <section key={title} aria-label={title}>
            <h3 className="text-sm text-muted">{title}</h3>
            <ul className="border-t border-border">
              {findings.map((finding) => (
                <Found key={finding.says} finding={finding} />
              ))}
            </ul>
          </section>
        ))}
      </div>
    </>
  );
}

function Found({ finding: { outcome, says, advice } }: { finding: Finding }) {
  return (
    <li className="flex gap-3 border-t border-border py-2 text-sm text-fg first:border-t-0">
      <span className={cx("w-16 shrink-0", TONE[outcome])}>{OUTCOME[outcome]}</span>
      <div className="flex min-w-0 flex-1 flex-col gap-1 break-words">
        <p>{says}</p>
        {advice && <p className="text-xs text-muted">{advice}</p>}
      </div>
    </li>
  );
}
