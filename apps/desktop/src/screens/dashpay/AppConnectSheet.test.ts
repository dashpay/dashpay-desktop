import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { BackendContext } from "../../api/queries";
import { ConnectFlow } from "../../dashpay/connect";
import { AppConnectSheet } from "./AppConnectSheet";

const nextFlowState: { phase: ConnectFlow["phase"]; returnFailed: boolean; label: string; waitingForNetwork: boolean; retryableLoad: boolean } = {
  phase: "done",
  returnFailed: false,
  label: "Yappr",
  waitingForNetwork: false,
  retryableLoad: false,
};

vi.mock("react", async (original) => {
  const react = await original<typeof import("react")>();
  const useSyncExternalStore: typeof react.useSyncExternalStore = (subscribe, get, server) =>
    react.useSyncExternalStore(subscribe, get, server ?? get);
  return { ...react, default: { ...react, useSyncExternalStore }, useSyncExternalStore };
});

vi.mock("../../dashpay/connect", async (original) => {
  const mod = await original<typeof import("../../dashpay/connect")>();
  class TestConnectFlow extends mod.ConnectFlow {
    constructor(
      api: ConstructorParameters<typeof mod.ConnectFlow>[0],
      walletId: string,
      linkId: string,
      returnsTo: string | null,
      onClose: () => void,
    ) {
      super(api, walletId, linkId, returnsTo, onClose);
      this.phase = nextFlowState.phase;
      this.returnFailed = nextFlowState.returnFailed;
      this.waitingForNetwork = nextFlowState.waitingForNetwork;
      this.retryableLoad = nextFlowState.retryableLoad;
      this.sheet = {
        request: "5e2d".repeat(10),
        appId: "a7c3e5f1".repeat(8),
        label: nextFlowState.label,
        appOwner: "5YpprwnerMk2Lq9XzDhcP4fT11111111111111111111",
        returnsTo,
        identities: [],
        bindings: [],
        encryption: false,
        terms: {
          fundingLimit: "5000000000",
          expiresAtMs: 1_900_000_000_000,
        },
        maxFundingLimit: "500000000000",
        maxExpiresAtMs: 1_950_000_000_000,
        earlierApproval: null,
        blockTimeMs: 1_800_000_000_000,
        groups: "00".repeat(32),
      };
    }
  }
  return { ...mod, ConnectFlow: TestConnectFlow };
});

afterEach(() => {
  nextFlowState.phase = "done";
  nextFlowState.returnFailed = false;
  nextFlowState.label = "Yappr";
  nextFlowState.waitingForNetwork = false;
  nextFlowState.retryableLoad = false;
});

function renderSheet(props: {
  returnsTo: string | null;
  walletConnect?: { host: string; verified: boolean };
  phase?: ConnectFlow["phase"];
  returnFailed?: boolean;
  waitingForNetwork?: boolean;
  retryableLoad?: boolean;
}) {
  nextFlowState.phase = props.phase ?? "done";
  nextFlowState.returnFailed = props.returnFailed ?? false;
  nextFlowState.waitingForNetwork = props.waitingForNetwork ?? false;
  nextFlowState.retryableLoad = props.retryableLoad ?? false;
  const fakeBackend = {} as never;
  return renderToStaticMarkup(
    createElement(
      QueryClientProvider,
      { client: new QueryClient() },
      createElement(
        BackendContext.Provider,
        { value: fakeBackend },
        createElement(AppConnectSheet, {
          walletId: "w-1",
          linkId: "a".repeat(32),
          returnsTo: props.returnsTo,
          walletConnect: props.walletConnect,
          network: { kind: "testnet", dirName: "testnet", unitName: "tDASH" },
          onClose: () => {},
        }),
      ),
    ),
  );
}

describe("AppConnectSheet", () => {
  it("says it is waiting for the Dash network and offers a retry after a temporary refusal", () => {
    const waiting = renderSheet({ returnsTo: "yappr.example", phase: "loading", waitingForNetwork: true });
    expect(waiting).toContain("Waiting for the Dash network");
    const retry = renderSheet({ returnsTo: "yappr.example", phase: "refused", retryableLoad: true });
    expect(retry).toContain('data-testid="connect-load-retry"');
    expect(retry).toContain("Try again");
  });

  it("renders connect-returns-to and Return button unchanged when walletConnect prop is absent", () => {
    const html = renderSheet({ returnsTo: "yappr.example", phase: "done" });
    expect(html).toContain('data-testid="connect-returns-to"');
    expect(html).toContain("Returns you to yappr.example");
    expect(html).not.toContain('data-testid="connect-walletconnect-origin"');
    expect(html).toContain('data-testid="connect-return"');
    expect(html).toContain("Return to yappr.example");
    expect(html).toContain('data-testid="connect-close"');

    const failedHtml = renderSheet({ returnsTo: "yappr.example", phase: "done", returnFailed: true });
    expect(failedHtml).toContain('data-testid="connect-return-failed"');
  });

  it("renders unverified WalletConnect origin, hides Return button and returnFailed hint, and keeps Close", () => {
    for (const phase of ["done", "denied", "refused"] as const) {
      const html = renderSheet({
        returnsTo: null,
        walletConnect: { host: "wc-test.localhost", verified: false },
        phase,
        returnFailed: true,
      });
      expect(html).toContain('data-testid="connect-walletconnect-origin"');
      expect(html).toContain("Requested over WalletConnect by wc-test.localhost — domain not verified");
      expect(html).not.toContain('data-testid="connect-returns-to"');
      expect(html).not.toContain('data-testid="connect-return"');
      expect(html).not.toContain('data-testid="connect-return-failed"');
      expect(html).toContain('data-testid="connect-close"');
    }

    // Even if returnsTo were non-null alongside walletConnect, Return and returnFailed stay hidden.
    const defensiveHtml = renderSheet({
      returnsTo: "wc-test.localhost",
      walletConnect: { host: "wc-test.localhost", verified: false },
      phase: "done",
      returnFailed: true,
    });
    expect(defensiveHtml).not.toContain('data-testid="connect-returns-to"');
    expect(defensiveHtml).not.toContain('data-testid="connect-return"');
    expect(defensiveHtml).not.toContain('data-testid="connect-return-failed"');
    expect(defensiveHtml).toContain('data-testid="connect-close"');
  });

  it("renders verified WalletConnect origin when walletConnect.verified is true", () => {
    const html = renderSheet({
      returnsTo: null,
      walletConnect: { host: "wc-test.localhost", verified: true },
      phase: "done",
    });
    expect(html).toContain('data-testid="connect-walletconnect-origin"');
    expect(html).toContain("Requested over WalletConnect by wc-test.localhost — verified domain");
  });
});
