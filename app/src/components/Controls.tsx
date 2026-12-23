import { useId, useState } from "react";
import { customSeconds, span, type Unit } from "@/lib/format.ts";
import type { Action, Mode } from "@/lib/protocol.ts";
import { Button } from "./Button.tsx";
import { Card } from "./Card.tsx";

/** The lengths offered outright, as in the tray's menu. */
const PRESETS = [30 * 60, 60 * 60, 4 * 60 * 60] as const;

const FIELD =
  "min-h-9 rounded-control border border-control-border bg-surface px-2 py-1 text-sm text-fg";

function override(mode: Mode, seconds: number | null): Action {
  return { action: "override", mode, seconds };
}

/** Everything that changes the gate: the offered allows, a block, a typed length, and auto. */
export function Controls({
  busy,
  canGoAutomatic,
  onAct,
}: {
  busy: boolean;
  canGoAutomatic: boolean;
  onAct: (action: Action) => void;
}) {
  const [amount, setAmount] = useState("90");
  const [unit, setUnit] = useState<Unit>("minutes");
  const [problem, setProblem] = useState<string | null>(null);
  const amountId = useId();
  const unitId = useId();
  const problemId = useId();

  const custom = (mode: Mode) => {
    const length = customSeconds(amount, unit);
    if ("error" in length) {
      setProblem(length.error);
      return;
    }
    setProblem(null);
    onAct(override(mode, length.seconds));
  };

  return (
    <Card title="Override">
      <div className="flex flex-col gap-4">
        <fieldset className="flex flex-col gap-2">
          <legend className="float-left mb-2 w-full text-sm text-fg">
            Let clients in now, even while the desk is in use, for
          </legend>
          <div className="grid grid-cols-2 gap-2">
            {PRESETS.map((seconds) => (
              <Button
                key={seconds}
                disabled={busy}
                aria-label={`Allow for ${span(seconds)}`}
                onClick={() => onAct(override("allow", seconds))}
              >
                {span(seconds)}
              </Button>
            ))}
            <Button
              disabled={busy}
              aria-label="Allow until I say"
              onClick={() => onAct(override("allow", null))}
            >
              Until I say
            </Button>
          </div>
        </fieldset>

        <div className="grid grid-cols-2 gap-2">
          <Button disabled={busy} onClick={() => onAct(override("block", null))}>
            Block until I say
          </Button>
          <Button disabled={busy || !canGoAutomatic} onClick={() => onAct({ action: "auto" })}>
            Back to automatic
          </Button>
        </div>

        <fieldset className="flex flex-col gap-2 border-t border-border pt-4">
          <legend className="float-left mb-2 w-full text-sm text-fg">
            Or for a length of your own
          </legend>
          <div className="flex flex-wrap items-center gap-2">
            <label htmlFor={amountId} className="sr-only">
              Amount
            </label>
            <input
              id={amountId}
              type="text"
              inputMode="numeric"
              autoComplete="off"
              value={amount}
              aria-invalid={problem !== null}
              aria-describedby={problemId}
              onChange={(event) => {
                setAmount(event.target.value);
                setProblem(null);
              }}
              className={`${FIELD} w-16 tabular-nums`}
            />
            <label htmlFor={unitId} className="sr-only">
              Unit
            </label>
            <select
              id={unitId}
              value={unit}
              onChange={(event) => setUnit(event.target.value === "hours" ? "hours" : "minutes")}
              className={FIELD}
            >
              <option value="minutes">minutes</option>
              <option value="hours">hours</option>
            </select>
            <Button
              disabled={busy}
              aria-label="Allow for this length"
              onClick={() => custom("allow")}
            >
              Allow
            </Button>
            <Button
              disabled={busy}
              aria-label="Block for this length"
              onClick={() => custom("block")}
            >
              Block
            </Button>
          </div>
          {/* Always there, so that a message does not move what is below it. */}
          <p id={problemId} aria-live="polite" className="min-h-5 text-sm text-blocked">
            {problem}
          </p>
        </fieldset>

        <p className="text-xs text-muted">
          The daemon decides who may override: the person at the desk, or an administrator. Neither
          override gets past the memory floor or the GPU cooldown.
        </p>
      </div>
    </Card>
  );
}
