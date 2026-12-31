import { expect, test } from "vitest";
import fixture from "../../fixtures/settings.json" with { type: "json" };
import type { SettingsAnswer } from "./protocol.ts";
import { PORT_CANDIDATES, SETTINGS } from "./scenes.ts";
import {
  clientsIn,
  NUMBER_NAMES,
  numberSays,
  suggestedPorts,
  typedClient,
  typedNumber,
  typedPort,
} from "./settings.ts";

/** What the shell sends, as its own tests wrote it. */
const answer = fixture as SettingsAnswer;

test("the shell's settings are read whole", () => {
  const { settings } = answer;
  if (!settings) throw new Error("the fixture has no settings");
  expect(clientsIn(settings)).toEqual([
    { list: "sources", value: "192.0.2.10" },
    { list: "sources", value: "2001:db8::10" },
    { list: "users", value: "ci-runner" },
  ]);
  for (const name of NUMBER_NAMES) {
    expect(settings[name].value).toBeTypeOf("number");
    expect(settings[name].default).toBeTypeOf("number");
  }
  // Every setting the daemon sends has a place in the window.
  const shown = ["file", "sources", "users", "gates_users", "ports", ...NUMBER_NAMES];
  expect(Object.keys(settings).sort()).toEqual(shown.sort());
});

test("a typed client is a machine if it is an address, and otherwise an account", () => {
  expect(typedClient(" 192.0.2.20 ")).toEqual({ list: "sources", value: "192.0.2.20" });
  expect(typedClient("2001:db8::20")).toEqual({ list: "sources", value: "2001:db8::20" });
  // The daemon says what is wrong with it.
  expect(typedClient("192.0.2.300")).toEqual({ list: "sources", value: "192.0.2.300" });
  expect(typedClient("ci-runner")).toEqual({ list: "users", value: "ci-runner" });
  expect(typedClient("PC\\build user")).toEqual({ list: "users", value: "PC\\build user" });
  expect(typedClient("  ")).toHaveProperty("error");
});

test("a typed port is one there can be", () => {
  expect(typedPort(" 08080 ")).toEqual({ list: "ports", value: "8080" });
  for (const text of ["", "0", "65536", "http", "80 81", "-1"]) {
    expect(typedPort(text)).toHaveProperty("error");
  }
});

test("a typed number is whole", () => {
  expect(typedNumber(" 15 ")).toEqual({ value: 15 });
  expect(typedNumber("0")).toEqual({ value: 0 });
  for (const text of ["", "ten", "1.5", "-3"]) expect(typedNumber(text)).toHaveProperty("error");
});

test("a number is said with its unit", () => {
  expect(numberSays("idle_minutes", 10)).toBe("10 minutes");
  expect(numberSays("idle_minutes", 1)).toBe("1 minute");
  expect(numberSays("min_mem_available_mib", 8192)).toBe("8192 MiB");
  expect(numberSays("min_mem_available_mib", 0)).toBe("off");
});

test("a port in use is offered with its usual services, unless it is gated already", () => {
  expect(suggestedPorts(SETTINGS, PORT_CANDIDATES)).toEqual([
    { list: "ports", value: "8080", says: "Usual for llama-swap, LocalAI or llama.cpp" },
    { list: "ports", value: "8188", says: "Usual for ComfyUI" },
  ]);
  expect(
    suggestedPorts({ ...SETTINGS, ports: ["8080", "8188", "11434"] }, PORT_CANDIDATES),
  ).toEqual([]);
  expect(suggestedPorts(SETTINGS, [])).toEqual([]);
});
