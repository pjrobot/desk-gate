import { useId, useState } from "react";
import { cx } from "@/lib/cx.ts";
import { customSeconds, span, type Unit } from "@/lib/format.ts";
import type { Action, Mode } from "@/lib/protocol.ts";
import { Button } from "./Button.tsx";

/** The lengths offered outright, as in the tray's menu. */
const PRESETS = [30 * 60, 60 * 60, 4 * 60 * 60] as const;

const FIELD =
  "min-h-9 rounded-control border border-control-border bg-surface px-2 py-1 text-sm text-fg";
const LEGEND = "float-left mb-1 w-full text-sm text-fg";

function override(mode: Mode, seconds: number | null): Action {
  return { action: "override", mode, seconds };
}

/**
 * Everything that changes the gate: the offered allows, a block, a typed length. The way back
 * to automatic is here only when no notice above already offers it.
 */
export function Controls({
  busy,
  offerAutomatic,
  onAct,
}: {
  busy: boolean;
  offerAutomatic: boolean;
  onAct: (action: Action) => void;
}) {
  const [amount, setAmount] = useState("90");
  const [unit, setUnit] = useState<Unit>("minutes");
  const [problem, setProblem] = useState<string | null>(null);
  const amountId = useId();
  const unitId = useId();
  const legendId = useId();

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
    <section
      aria-label="Override"
      className="flex flex-col gap-2 rounded-card border border-border bg-surface p-3"
    >
      <fieldset>
        <legend className={LEGEND}>Let clients in, even while the desk is in use, for</legend>
        <div className="grid w-full grid-cols-2 gap-2">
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

      <fieldset>
        {/* The legend gives way to what is wrong with the length, so nothing below it moves. */}
        <legend id={legendId} aria-live="polite" className={cx(LEGEND, problem && "text-blocked")}>
          {problem ?? "Or allow or block for a length of your own"}
        </legend>
        <div className="flex w-full flex-wrap items-center gap-2">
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
            aria-describedby={legendId}
            onChange={(event) => {
              setAmount(event.target.value);
              setProblem(null);
            }}
            className={`${FIELD} w-14 tabular-nums`}
          />
          <label htmlFor={unitId} className="sr-only">
            Unit
          </label>
          <select
            id={unitId}
            value={unit}
            onChange={(event) => setUnit(event.target.value === "hours" ? "hours" : "minutes")}
            className={`${FIELD} min-w-0 flex-1`}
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
      </fieldset>

      <div className={cx("grid gap-2", offerAutomatic ? "grid-cols-2" : "grid-cols-1")}>
        <Button disabled={busy} onClick={() => onAct(override("block", null))}>
          Block until I say
        </Button>
        {offerAutomatic && (
          <Button disabled={busy} onClick={() => onAct({ action: "auto" })}>
            Back to automatic
          </Button>
        )}
      </div>
    </section>
  );
}
