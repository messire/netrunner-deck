import { expect, it } from "vitest";
import type { SignIn } from "./providers";
import { followSignIn } from "./signIn";

const at = (state: SignIn["state"], why: string | null = null) => ({ job: "j", state, why, url: null, code: null, until_ms: null }) as unknown as SignIn;
const follow = (answers: (SignIn | Error)[], alive = () => true) => {
  const seen: string[] = [];
  return { seen, end: followSignIn(at("open"), {
    status: async () => { const a = answers.shift()!; if (a instanceof Error) throw a; return a; }, alive, wait: async () => {},
    onAt: (s) => seen.push(s.state), onLost: (e) => seen.push(e === null ? "contact" : "lost"), ended: (s) => s.why ?? s.state,
  }) };
};

it("a lost contact ends no sign-in: the same job is asked about again (#142)", async () => {
  const x = follow([new Error("no answer within 20s"), new Error("the link is closed"), at("open"), at("done")]);
  expect(await x.end).toBe("done");
  expect(x.seen).toEqual(["open", "lost", "lost", "contact", "open", "contact", "done"]);
});
it("it ends when it failed, ran out, or the node knows nothing of it", async () => {
  await expect(follow([at("failed", "denied there")]).end).rejects.toThrow("denied there");
  await expect(follow([at("expired")]).end).rejects.toThrow("expired");
  await expect(follow([new Error("the server refused deck.providers.signin.status: not_found: no such job")]).end).rejects.toThrow("not_found");
});
it("a closed card asks no more", async () => { let n = 0; expect(await follow([at("open"), at("open")], () => ++n < 3).end).toBe("closed"); });
