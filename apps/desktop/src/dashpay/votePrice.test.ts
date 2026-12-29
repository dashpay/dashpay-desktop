// The name step's "Fee: about …": only what this wallet would pay, the way it is paid, whatever another way left in the
// cache.

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { expect, it, vi } from "vitest";
import { dashpayKeys, refusedPrice, useVotePrice } from "./queries";
import type { AppError } from "../api/generated/types";
import { RegistrationWizard, type WizardMode } from "./wizard";

vi.mock("../api/queries", async (original) => ({ ...(await original<object>()), useBackend: () => ({}) }));

const INVITATION: WizardMode = { kind: "invitation", linkId: "l", contestedAllowed: true, inviter: null };

function price(begin: (wiz: RegistrationWizard) => void, enabled = true) {
  const client = new QueryClient();
  const cached = { core: 25_000_000, shielded: 30_000_000, ID1: 22_000_000 };
  for (const [votePrice, duffs] of Object.entries(cached)) client.setQueryData([...dashpayKeys.quote("w"), "diana", { votePrice }], duffs);
  const wiz = new RegistrationWizard({} as never, "w");
  begin(wiz);
  let got: number | null | undefined;
  const Read = () => {
    got = useVotePrice(wiz, "diana", enabled);
    return null;
  };
  renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(Read)));
  return got;
}

it("is the chosen way's own price", () => {
  expect(price((wiz) => wiz.begin({ kind: "core" }))).toBe(25_000_000);
  expect(price((wiz) => (wiz.begin({ kind: "core" }), wiz.setSource("shielded")))).toBe(30_000_000);
  expect(price((wiz) => wiz.begin({ kind: "credits", identity: "ID1", extra: true }))).toBe(22_000_000);
});

it("is not known yet for a way not read", () => {
  expect(price((wiz) => (wiz.begin({ kind: "core" }), wiz.setSource("platform")))).toBeUndefined();
  expect(price((wiz) => wiz.begin({ kind: "credits", identity: "ID2", extra: true }))).toBeUndefined();
});

it("is none for an invitation, before what pays is chosen, or for a name with no vote, though the Dash wallet's is cached", () => {
  expect(price((wiz) => wiz.begin(INVITATION))).toBeNull();
  expect(price((wiz) => wiz.begin({ kind: "core" }, "name", true))).toBeNull();
  expect(price((wiz) => wiz.begin({ kind: "core" }), false)).toBeNull();
});

it("is none once its read failed, and while it is read again: the name step's empty room goes and stays away", async () => {
  const client = new QueryClient();
  const key = [...dashpayKeys.quote("w"), "diana", { votePrice: "platform" }];
  const failing = () => Promise.reject(new Error("no answer"));
  const wiz = new RegistrationWizard({} as never, "w");
  wiz.begin({ kind: "core" });
  wiz.setSource("platform");
  const read = () => {
    let got: number | null | undefined;
    const Read = () => {
      got = useVotePrice(wiz, "diana", true);
      return null;
    };
    renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(Read)));
    return got;
  };
  expect(read()).toBeUndefined();
  await client.prefetchQuery({ queryKey: key, queryFn: failing, retry: false });
  expect(read()).toBeNull();
  void client.prefetchQuery({ queryKey: key, queryFn: () => new Promise(() => undefined), retry: false });
  expect(client.getQueryState(key)?.status).toBe("pending");
  expect(read()).toBeNull();
});

it("is none where a Shielded quote answers with no amount to pay", () => {
  const client = new QueryClient();
  client.setQueryData([...dashpayKeys.quote("w"), "diana", { votePrice: "shielded" }], null);
  const wiz = new RegistrationWizard({} as never, "w");
  wiz.begin({ kind: "core" });
  wiz.setSource("shielded");
  let got: number | null | undefined;
  const Read = () => {
    got = useVotePrice(wiz, "diana", true);
    return null;
  };
  renderToStaticMarkup(createElement(QueryClientProvider, { client }, createElement(Read)));
  expect(got).toBeNull();
});

it("is what a refusal for too little Platform balance says the name takes, but not what only its first address lacks", () => {
  const refused = (needed: string, available: string): AppError => ({ code: "platform.insufficient_credits", message: "m", data: { kind: "credits", needed, available } });
  expect(refusedPrice(refused("22481500000", "10000000000"))).toBe(22_481_500);
  expect(refusedPrice(refused("481600000", "481550000"))).toBeNull();
  expect(refusedPrice({ code: "platform.unavailable", message: "m", data: null } satisfies AppError)).toBeNull();
  expect(refusedPrice(new Error("no answer"))).toBeNull();
});
