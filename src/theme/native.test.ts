import { describe, expect, it, vi } from "vitest";
import type { ThemeVariant } from "./contract";
import { followThemeNative, windowColour } from "./native";
import { netrunner } from "./themes/netrunner";
import { plain } from "./fixtures/plain";

const NR = netrunner.variants.dark!, LIGHT = plain.variants.light!, DARK = plain.variants.dark!;
const at = (variant: ThemeVariant, id = "x") => ({ variant, family: { id } });

describe("native window background", () => {
  it("is the variant's app surface", () => {
    expect(windowColour(NR)).toEqual([0x0b, 0x06, 0x09]);
    expect(windowColour(LIGHT)).toEqual([0xfa, 0xfa, 0xfa]);
  });

  it("is set only when it differs from what the window shows: a Netrunner Dark start never calls the native API", async () => {
    let fn: ((r: ReturnType<typeof at>) => void) | null = null;
    const onApplied = (f: typeof fn) => { fn = f; f!(at(NR, "netrunner")); return () => { fn = null; }; };
    const set = vi.fn(async (_: [number, number, number]) => {});
    const off = followThemeNative(onApplied as never, set, windowColour(NR));
    expect(set).not.toHaveBeenCalled();
    fn!(at(LIGHT)); fn!(at(LIGHT)); fn!(at(DARK)); fn!(at(NR));
    expect(set.mock.calls.map((c) => c[0])).toEqual([windowColour(LIGHT), windowColour(DARK), windowColour(NR)]);
    off();
    expect(fn).toBeNull();
  });

  it("keeps the window as it is for a surface it cannot give the native API, and survives a refusal", async () => {
    const odd: ThemeVariant = JSON.parse(JSON.stringify(LIGHT));
    odd.tokens["surface-app"] = "rgba(0,0,0,.5)";
    expect(windowColour(odd)).toBeNull();
    const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
    const set = vi.fn(async () => { throw new Error("not allowed"); });
    let fn: ((r: ReturnType<typeof at>) => void) | null = null;
    followThemeNative(((f: typeof fn) => { fn = f; return () => {}; }) as never, set, windowColour(NR));
    fn!(at(odd)); expect(set).not.toHaveBeenCalled();
    fn!(at(LIGHT)); await Promise.resolve(); await Promise.resolve();
    expect(set).toHaveBeenCalledTimes(1);
    expect(warn).toHaveBeenCalled();
    warn.mockRestore();
  });
});
