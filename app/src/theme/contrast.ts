/**
 * WCAG 2.2 contrast between the colour tokens, and reading the themes out of the token
 * stylesheet. Used only by the tests.
 */

function linear(channel: number): number {
  const c = channel / 255;
  return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
}

const HEX = /^#[0-9a-f]{6}$/i;

/** Relative luminance of a #rrggbb colour. */
export function luminance(hex: string): number {
  if (!HEX.test(hex)) throw new Error(`not a #rrggbb colour: ${hex}`);
  const channel = (at: number) => linear(Number.parseInt(hex.slice(at, at + 2), 16));
  return 0.2126 * channel(1) + 0.7152 * channel(3) + 0.0722 * channel(5);
}

/** The contrast ratio between two colours, from 1 to 21. */
export function contrast(a: string, b: string): number {
  const [light, dark] = [luminance(a), luminance(b)].sort((x, y) => y - x) as [number, number];
  return (light + 0.05) / (dark + 0.05);
}

export type Tokens = ReadonlyMap<string, string>;

/**
 * Every custom property, by the at-rules and selector that hold it, joined with " > ".
 * Comments are dropped and whitespace in selectors is collapsed.
 */
export function blocks(css: string): Map<string, Map<string, string>> {
  const found = new Map<string, Map<string, string>>();
  const stack: string[] = [];
  let buffer = "";
  const declare = () => {
    const match = /^\s*--([\w-]+)\s*:\s*([^;]+?)\s*$/.exec(buffer);
    if (match?.[1] && match[2] && stack.length > 0) {
      const key = stack.join(" > ");
      const block = found.get(key) ?? new Map<string, string>();
      block.set(match[1], match[2]);
      found.set(key, block);
    }
    buffer = "";
  };
  for (const char of css.replace(/\/\*[\s\S]*?\*\//g, "")) {
    if (char === "{") {
      stack.push(buffer.trim().replace(/\s+/g, " "));
      buffer = "";
    } else if (char === "}") {
      declare();
      stack.pop();
    } else if (char === ";") {
      declare();
    } else {
      buffer += char;
    }
  }
  return found;
}

export const LIGHT = ":root";
export const DARK_SYSTEM = '@media (prefers-color-scheme: dark) > :root:not([data-theme="light"])';
export const DARK_CHOSEN = ':root[data-theme="dark"]';

/** The themes a person can be shown: each dark block laid over the light one. */
export function themes(css: string): Map<string, Tokens> {
  const all = blocks(css);
  const light = all.get(LIGHT);
  if (!light) throw new Error("the stylesheet has no :root block");
  const over = (key: string): Tokens => {
    const block = all.get(key);
    if (!block) throw new Error(`the stylesheet has no ${key} block`);
    return new Map([...light, ...block]);
  };
  return new Map([
    ["light", light],
    ["dark (system)", over(DARK_SYSTEM)],
    ["dark (chosen)", over(DARK_CHOSEN)],
  ]);
}
