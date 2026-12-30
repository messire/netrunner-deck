import { expect, it } from "vitest";
import { accountsOf, afterFailure, answered, type KeptAccounts } from "./accounts";
import type { AccountList } from "./api";

const list = (...emails: string[]): AccountList => ({ managed: true, activeAccountNumber: 1, accounts: emails.map((email, i) => ({ number: i + 1, email, active: i === 0 }) as AccountList["accounts"][number]) });
const A = list("ann@example.com", "bob@example.com"), B = list("eve@example.com");

/** What App keeps, and the server on screen; `later` is an answer that comes when it is called. */
const scene = () => {
  let kept: KeptAccounts | undefined, on: string | null = "a";
  return {
    show: (server: string | null) => { on = server; },
    later: (server: string | null, l: AccountList) => () => { kept = answered(kept, on, server, l); },
    fails: (server: string | null) => () => { kept = afterFailure(kept, server); },
    seen: () => accountsOf(kept, on),
  };
};

it("a node shows no accounts of another one: not while it is asked, not when it fails", () => {
  const x = scene();
  x.later("a", A)();
  x.show("b");
  expect(x.seen()).toBeUndefined();
  x.fails("b")();
  expect(x.seen()).toBeUndefined();
});
it("a late SWITCH or REMOVE of A changes nothing of B", () => {
  const x = scene();
  x.later("a", A)();
  const switched = x.later("a", list("bob@example.com")), removed = x.later("a", list("ann@example.com"));
  x.show("b");
  switched();
  expect(x.seen()).toBeUndefined();
  x.later("b", B)();
  removed();
  expect(x.seen()).toBe(B);
});
it("back on A, its late answer counts again", () => {
  const x = scene(), next = list("bob@example.com");
  x.later("a", A)();
  const switched = x.later("a", next);
  x.show("b");
  x.later("b", B)();
  x.show("a");
  expect(x.seen()).toBeUndefined();
  switched();
  expect(x.seen()).toBe(next);
});
it("a node that fails keeps its own last list; one that kept none before has nothing to show", () => {
  const x = scene();
  x.later("a", A)();
  x.fails("a")();
  expect(x.seen()).toBe(A);
  x.later("a", { managed: false, activeAccountNumber: null, accounts: [] })();
  x.fails("a")();
  expect(x.seen()).toBeUndefined();
});
it("the only node of an older Deck has no name, or an empty one", () => {
  const x = scene();
  x.show("");
  x.later(null, A)();
  expect(x.seen()).toBe(A);
});
