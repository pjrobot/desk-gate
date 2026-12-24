/**
 * The state icons, as pixel art on a 16 by 16 grid: a gatehouse, after the gate on the screen
 * of the project's mark. One drawing serves the tray (scripts/make-icons.ts writes the PNGs)
 * and the window (components/StateIcon.tsx draws the same grid as SVG).
 *
 * Every state differs in shape, not only in colour: an open arch with the portcullis raised,
 * a lowered portcullis, a warning triangle over it, a clock over either, and a question mark
 * in an empty arch.
 */

export const TRAY_STATES = [
  "allowed",
  "blocked",
  "safety",
  "override_allow",
  "override_block",
  "unreachable",
] as const;

export type TrayState = (typeof TRAY_STATES)[number];

/** What a pixel is painted with. The tray and the window each map these to colours. */
export type Ink = "outline" | "stone" | "allowed" | "blocked" | "safety" | "unknown" | "paper";

export type Grid = readonly (readonly (Ink | null)[])[];

export const SIZE = 16;

/** The gatehouse is 15 wide, so that the arch has a middle column. */
const WIDTH = 15;
const MERLONS = [0, 6, 12] as const;
const MERLON_WIDTH = 3;
const WALL_TOP = 3;
/** The bars of the portcullis; the gaps between them are the odd columns. */
const BARS = [4, 6, 8, 10] as const;
const CROSSBARS = [9, 12] as const;

function inWall(x: number, y: number): boolean {
  if (x < 0 || x >= WIDTH || y < 0 || y >= SIZE) return false;
  if (y >= WALL_TOP) return true;
  return MERLONS.some((left) => x >= left && x < left + MERLON_WIDTH);
}

function inArch(x: number, y: number): boolean {
  if (y === 6) return x >= 5 && x <= 9;
  if (y === 7) return x >= 4 && x <= 10;
  return y >= 8 && y < SIZE && x >= 3 && x <= 11;
}

const NEIGHBOURS = [
  [0, -1],
  [1, 0],
  [0, 1],
  [-1, 0],
] as const;

/** A wall pixel on the edge of the wall, or beside the arch. The ground row stays stone. */
function isOutline(x: number, y: number): boolean {
  return NEIGHBOURS.some(([dx, dy]) => {
    const nx = x + dx;
    const ny = y + dy;
    if (ny >= SIZE) return false;
    return !inWall(nx, ny) || inArch(nx, ny);
  });
}

type Canvas = (Ink | null)[][];

function gatehouse(arch: (x: number, y: number) => Ink): Canvas {
  const canvas: Canvas = [];
  for (let y = 0; y < SIZE; y++) {
    const row: (Ink | null)[] = [];
    for (let x = 0; x < SIZE; x++) {
      if (!inWall(x, y)) row.push(null);
      else if (inArch(x, y)) row.push(arch(x, y));
      else row.push(isOutline(x, y) || y === SIZE - 1 ? "outline" : "stone");
    }
    canvas.push(row);
  }
  return canvas;
}

const isBar = (x: number) => BARS.some((bar) => bar === x);

/** The portcullis raised: only its points show, under the top of the arch. */
function raised(x: number, y: number): Ink {
  return y <= 8 && isBar(x) ? "outline" : "allowed";
}

/** The portcullis down: a grille over `gap`. */
function lowered(gap: Ink): (x: number, y: number) => Ink {
  return (x, y) => (isBar(x) || CROSSBARS.some((bar) => bar === y) ? "outline" : gap);
}

const QUESTION = ["..###..", ".#...#.", ".....#.", "....#..", "...#...", ".......", "...#..."];

function unanswered(x: number, y: number): Ink {
  const row = QUESTION[y - 8];
  return row?.[x - 4] === "#" ? "outline" : "unknown";
}

/**
 * A 7 by 7 badge, stamped over the bottom right corner. `#` is outline, `o` is `fill`. The
 * gatehouse is cut away for a pixel around it, so that the badge reads as a separate thing.
 */
function stamp(canvas: Canvas, badge: readonly string[], fill: Ink): void {
  const left = SIZE - 7;
  const top = SIZE - 7;
  for (let y = top - 1; y < SIZE; y++) canvas[y]?.fill(null, left - 1);
  badge.forEach((line, dy) => {
    [...line].forEach((mark, dx) => {
      const row = canvas[top + dy];
      if (!row || mark === ".") return;
      row[left + dx] = mark === "#" ? "outline" : fill;
    });
  });
}

const WARNING = ["...#...", "..#o#..", ".#o#o#.", ".#o#o#.", "#ooooo#", "#oo#oo#", "#######"];
const CLOCK = [".#####.", "#oo#oo#", "#oo#oo#", "#oo##o#", "#ooooo#", "#ooooo#", ".#####."];

export function art(state: TrayState): Grid {
  switch (state) {
    case "allowed":
      return gatehouse(raised);
    case "blocked":
      return gatehouse(lowered("blocked"));
    case "safety": {
      const canvas = gatehouse(lowered("safety"));
      stamp(canvas, WARNING, "safety");
      return canvas;
    }
    case "override_allow": {
      const canvas = gatehouse(raised);
      stamp(canvas, CLOCK, "paper");
      return canvas;
    }
    case "override_block": {
      const canvas = gatehouse(lowered("blocked"));
      stamp(canvas, CLOCK, "paper");
      return canvas;
    }
    case "unreachable":
      return gatehouse(unanswered);
  }
}

export interface Run {
  x: number;
  y: number;
  width: number;
  ink: Ink;
}

/** The grid as horizontal runs of one ink, so that a drawing needs few rectangles. */
export function runs(grid: Grid): Run[] {
  const found: Run[] = [];
  grid.forEach((row, y) => {
    let open: Run | undefined;
    row.forEach((ink, x) => {
      if (open && ink === open.ink) {
        open.width += 1;
        return;
      }
      open = ink ? { x, y, width: 1, ink } : undefined;
      if (open) found.push(open);
    });
  });
  return found;
}

/**
 * The tray's colours. They are fixed, because a tray icon is a picture and cannot follow the
 * panel's theme: the dark outline carries it on a light panel, the pale stone on a dark one.
 */
export const TRAY_PALETTE: Readonly<Record<Ink, readonly [number, number, number]>> = {
  outline: [0x1f, 0x23, 0x28],
  stone: [0xf2, 0xef, 0xe6],
  allowed: [0x3f, 0xb9, 0x50],
  blocked: [0xe5, 0x53, 0x4b],
  safety: [0xf2, 0xb3, 0x3d],
  unknown: [0x9a, 0xa0, 0xa6],
  paper: [0xff, 0xff, 0xff],
};
