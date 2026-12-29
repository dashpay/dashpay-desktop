// A step that goes from one name to another keeps count of which votes it read again: by the name, not by the vote's end alone.

import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { NameAvailability, NetworkInfo } from "../api/generated/types";
import { BackendContext } from "../api/queries";
import { useVote } from "./queries";

afterEach(() => vi.unstubAllGlobals());

it("an overdue open answer is read again once for each name, though both votes end in the same second", async () => {
  const noop = () => {};
  vi.stubGlobal("window", { HTMLIFrameElement: class {} });
  vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
  const root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: { addEventListener: noop, removeEventListener: noop }, addEventListener: noop, removeEventListener: noop } as unknown as Element);
  const client = new QueryClient();
  const endsAt = Math.floor(Date.now() / 1000) + 60;
  const nameAvailability = vi.fn(async (_wallet: string, _label: string): Promise<NameAvailability> => ({ kind: "contestOpen", endsAt, contenders: 1, joinable: true }));
  const backend = { nameAvailability, checkUsername: async () => ({ valid: true, contested: true }) } as unknown as Backend;
  const network = { kind: "testnet", dirName: "testnet" } as NetworkInfo;
  const Step = ({ label }: { label: string }) => (useVote("w", label, network), null);
  const asked = (label: string) => nameAvailability.mock.calls.filter((c) => c[1] === label).length;
  for (const label of ["wilma", "betty"]) {
    await act(async () => root.render(createElement(QueryClientProvider, { client }, createElement(BackendContext.Provider, { value: backend }, createElement(Step, { label })))));
    for (let i = 0; i < 20; i++) await act(() => new Promise<void>((next) => setTimeout(next, 5)));
    expect(asked(label), label).toBe(2);
  }
  await act(async () => root.unmount());
  client.clear();
});
