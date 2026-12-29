import { expect, it, vi } from "vitest";

const { invoke } = vi.hoisted(() => ({ invoke: vi.fn(async () => ({ state: "ok", result: {} })) }));
vi.mock("./tauri", () => ({ invoke, listen: vi.fn() }));
import { api } from "./api";

/** The usage report counts them as said through Deck (#129). */
it("only the user's own words say that they come from Deck", async () => {
  const params = async (call: Promise<unknown>) => { await call; return (invoke.mock.lastCall as unknown as [string, { params: object }])[1].params; };
  expect(await params(api.command("w1:p1", "send", { text: "hi" }))).toEqual({ text: "hi", origin: "desktop" });
  expect(await params(api.command("w1:p1", "rewind", { text: "hi", at: "u1" }))).toEqual({ text: "hi", at: "u1", origin: "desktop" });
  expect(await params(api.command("w1:p1", "interrupt"))).toEqual({});
  expect(await params(api.reportReply("w1:p1", { event: "e", text: "ok", images: [], reply_id: "r" }))).toMatchObject({ text: "ok", origin: "desktop" });
});
