import { useId, useRef, useState } from "react";
import { backend } from "@/lib/backend.ts";
import type { OverrideView } from "@/lib/describe.ts";
import { span } from "@/lib/format.ts";
import {
  isPreset,
  type Length,
  type Picked,
  PRESETS,
  request,
  shortLength,
  shownLength,
} from "@/lib/length.ts";
import type { Action, Mode } from "@/lib/protocol.ts";
import { Button } from "./Button.tsx";
import { CustomLength } from "./CustomLength.tsx";

const LABEL: Readonly<Record<Mode, string>> = { allow: "Allow", block: "Block" };

/**
 * Everything that changes the gate. The switch says who decides: the person, either way, or
 * the daemon. The lengths are for the next Allow or Block, and change one already in force.
 */
export function Controls({
  override,
  busy,
  onAct,
}: {
  override: OverrideView | null;
  busy: boolean;
  onAct: (action: Action) => void;
}) {
  const [picked, setPicked] = useState<Picked>({ length: 30 * 60, until: null });
  const dialog = useRef<HTMLDialogElement>(null);
  const lengthsId = useId();

  const ask = (mode: Mode, length: Length) => {
    setPicked({ length, until: length === null ? null : backend.now() + length });
    onAct({ action: "override", mode, seconds: length });
  };
  const pick = (length: Length) => {
    if (override) ask(override.mode, length);
    else setPicked({ length, until: null });
  };

  const shown = shownLength(override, picked);
  const on = override?.mode ?? "picked";
  const custom = shown != null && !isPreset(shown) ? shown : null;

  const side = (mode: Mode) => {
    const words = request(mode, picked.length === null ? null : span(picked.length));
    return (
      <Button
        size="large"
        on={override?.mode === mode ? mode : null}
        aria-pressed={override?.mode === mode}
        aria-label={words}
        title={words}
        disabled={busy}
        onClick={() => ask(mode, picked.length)}
      >
        {LABEL[mode]}
      </Button>
    );
  };

  return (
    <section aria-label="Override" className="flex flex-col gap-3">
      {/* biome-ignore lint/a11y/useSemanticElements: a fieldset cannot be a grid in every webview */}
      <div
        role="group"
        aria-label="Who may use the GPU"
        className="frame frame-quiet grid grid-cols-3 gap-2 bg-sunken p-2"
      >
        {side("allow")}
        <Button
          size="large"
          on={override ? null : "picked"}
          aria-pressed={!override}
          title="Let desk-gate decide"
          disabled={busy}
          onClick={() => onAct({ action: "auto" })}
        >
          Automatic
        </Button>
        {side("block")}
      </div>

      {/* biome-ignore lint/a11y/useSemanticElements: a fieldset cannot be a grid in every webview */}
      <div role="group" aria-labelledby={lengthsId} className="flex flex-col gap-2 px-0.5">
        <p id={lengthsId} className="text-center text-xs text-muted">
          {override ? "Change how long it lasts, from now" : "How long Allow or Block will last"}
        </p>
        <div className="flex flex-wrap gap-2">
          {PRESETS.map(({ length, label }) => (
            <Button
              key={label}
              className="grow"
              on={shown === length ? on : null}
              aria-pressed={shown === length}
              disabled={busy}
              onClick={() => pick(length)}
            >
              {label}
            </Button>
          ))}
          <Button
            className="grow"
            on={custom === null ? null : on}
            aria-pressed={custom !== null}
            aria-haspopup="dialog"
            aria-label={custom === null ? undefined : `${shortLength(custom)}, custom length`}
            disabled={busy}
            onClick={() => dialog.current?.showModal()}
          >
            {custom === null ? "Custom" : shortLength(custom)}
          </Button>
        </div>
      </div>
      <CustomLength dialog={dialog} on={on} onApply={pick} />
    </section>
  );
}
