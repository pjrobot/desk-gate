import { art, type Ink, runs, SIZE, type TrayState } from "@/lib/icon-art.ts";

const FILL: Readonly<Record<Ink, string>> = {
  outline: "fill-icon-outline",
  stone: "fill-icon-stone",
  allowed: "fill-icon-allowed",
  blocked: "fill-icon-blocked",
  safety: "fill-icon-safety",
  unknown: "fill-icon-unknown",
  paper: "fill-icon-paper",
};

/**
 * The tray's picture for a state, drawn from the same pixel art. It is decoration here: the
 * words beside it say what it shows.
 */
export function StateIcon({ state, className }: { state: TrayState; className?: string }) {
  return (
    <svg
      viewBox={`0 0 ${SIZE} ${SIZE}`}
      shapeRendering="crispEdges"
      aria-hidden="true"
      focusable="false"
      className={className}
    >
      {runs(art(state)).map((run) => (
        <rect
          key={`${run.x}-${run.y}`}
          x={run.x}
          y={run.y}
          width={run.width}
          height={1}
          className={FILL[run.ink]}
        />
      ))}
    </svg>
  );
}
