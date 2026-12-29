import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { Backend } from "../api/backend";
import type { IdentitySummary, LinkRoute, NetworkInfo } from "../api/generated/types";
import { BackendContext } from "../api/queries";
import { openLinkText } from "../app/shellBridge";
import { ui } from "../app/ui";
import { MAX_IMAGE_BYTES } from "../contacts/add";
import { CONNECT_LINKS } from "../fixture/connect";
import { appError } from "../onboarding/testWorld";
import { ConnectAppSheet } from "../screens/dashpay/ConnectAppSheet";
import { ProfileHeader } from "../screens/dashpay/MyProfile";
import { ConnectedAppsCard } from "../screens/settings/ConnectedApps";
import { ConnectEntryModel, type ConnectEntryApi } from "./connectEntry";

vi.mock("../contacts/queries", async (original) => ({
  ...(await original<typeof import("../contacts/queries")>()),
  useMyUserLink: () => ({ data: "dashpay://user?username=alice", error: null, isError: false, isFetching: false, refetch: () => undefined }),
  useScreenScanMode: () => ({ data: "picker" as const, isPending: false, isError: false }),
}));
vi.mock("../api/queries", async (original) => ({ ...(await original<typeof import("../api/queries")>()), useKeyless: () => false }));
vi.mock("../dashpay/profileQueries", async (original) => ({
  ...(await original<typeof import("../dashpay/profileQueries")>()),
  useAvatar: () => null,
}));

const initialUi = ui.get();

afterEach(() => {
  ui.set(initialUi);
  vi.unstubAllGlobals();
});

const FIXTURE_CONNECT_URI = "dashpay://connect?v=2&fixture=1";
const CONNECT_ROUTE: LinkRoute = { kind: "appConnect", linkId: CONNECT_LINKS.ok, returnsTo: null };

function makeApi(overrides: Partial<ConnectEntryApi> = {}): ConnectEntryApi {
  return {
    routeLink: vi.fn(async (_network: string, text: string): Promise<LinkRoute> => {
      if (text.trim() === FIXTURE_CONNECT_URI) return CONNECT_ROUTE;
      if (text.trim().startsWith("dash:")) {
        return { kind: "pay", uri: { address: "yQ5k111111111111111111111111111111", amount: null, label: null, message: null, memo: null }, username: null };
      }
      if (text.trim().startsWith("dashpay://connect?broken")) {
        return { kind: "rejected", reason: { kind: "connect", reason: "invalid" } };
      }
      return { kind: "rejected", reason: { kind: "notALink" } };
    }),
    scanQrFile: vi.fn(async () => null),
    scanQrImage: vi.fn(async () => []),
    scanQrScreen: vi.fn(async () => null),
    cancelScreenScan: vi.fn(async () => null),
    ...overrides,
  };
}

describe("openLinkText with only: appConnect", () => {
  it("routes a valid connect link through backend.routeLink and opens AppConnectSheet", async () => {
    const api = makeApi();
    const why = await openLinkText(api, "testnet", `  ${FIXTURE_CONNECT_URI}  `, { only: "appConnect" });
    expect(why).toBeNull();
    expect(api.routeLink).toHaveBeenCalledWith("testnet", `  ${FIXTURE_CONNECT_URI}  `);
    expect(ui.get().appConnect).toEqual({ linkId: CONNECT_LINKS.ok, returnsTo: null });
  });

  it("refuses non-connect links without navigating or opening them", async () => {
    ui.set({ route: "profile" });
    const routes: LinkRoute[] = [
      { kind: "pay", uri: { address: "yQ5k111111111111111111111111111111", amount: null, label: null, message: null, memo: null }, username: null },
      { kind: "addContact", identity: "ID", username: "bob" },
      { kind: "scanQr" },
      { kind: "paymentRequest", request: { uri: "dash:?r=https://shop.example/pr", host: "shop.example" } },
      { kind: "rejected", reason: { kind: "notALink" } },
    ];
    for (const route of routes) {
      const api = makeApi({ routeLink: vi.fn(async () => route) });
      const why = await openLinkText(api, "testnet", "dash:yQ5k111111111111111111111111111111", { only: "appConnect" });
      expect(why).toContain("dashpay://connect");
      expect(ui.get().route).toBe("profile");
      expect(ui.get().appConnect).toBeNull();
    }
  });

  it.each([
    "dashpay://invite?c=secret",
    "https://invitations.dashpay.io/applink?c=secret",
    "https://dashpay.onelink.me/abc?af_dp=dashpay%3A%2F%2Finvite%3Fc%3Dsecret",
  ])("refuses invitation links without calling routeLink so they are never stashed", async (text) => {
    const api = makeApi();
    const why = await openLinkText(api, "testnet", text, { only: "appConnect" });
    expect(why).toContain("dashpay://connect");
    expect(api.routeLink).not.toHaveBeenCalled();
    expect(ui.get().appConnect).toBeNull();
  });

  it("preserves specific App Connect and length rejection messages", async () => {
    const cases: [LinkRoute, string][] = [
      [{ kind: "rejected", reason: { kind: "connect", reason: "invalid" } }, "sign-in request can't be read"],
      [{ kind: "rejected", reason: { kind: "connect", reason: "unsupported" } }, "doesn't support"],
      [{ kind: "rejected", reason: { kind: "connect", reason: "needsNewerWallet" } }, "newer version"],
      [{ kind: "rejected", reason: { kind: "connect", reason: "busy" } }, "Too many sign-ins in progress"],
      [{ kind: "rejected", reason: { kind: "tooLong" } }, "too long"],
    ];
    for (const [route, expected] of cases) {
      const api = makeApi({ routeLink: vi.fn(async () => route) });
      const why = await openLinkText(api, "testnet", "dashpay://connect?x=1", { only: "appConnect" });
      expect(why).toContain(expected);
      expect(ui.get().appConnect).toBeNull();
    }
  });

  it("says a refused link is not accepted, not the engine's words", async () => {
    const api = makeApi({ routeLink: vi.fn(async () => Promise.reject(appError("invalid_argument", null, "bad network"))) });
    const why = await openLinkText(api, "testnet", FIXTURE_CONNECT_URI, { only: "appConnect" });
    expect(why).toBe("This isn't accepted. Check it and try again.");
  });
});

describe("ConnectEntryModel", () => {
  it("validates, pastes from clipboard, and submits a valid connect link", async () => {
    const api = makeApi();
    const opened = vi.fn();
    const model = new ConnectEntryModel(api, "testnet", opened);

    expect(model.canSubmit).toBe(false);
    expect(await model.pasteClipboard(async () => "   ")).toBe(false);
    expect(model.problem).toContain("clipboard is empty");

    expect(await model.pasteClipboard(async () => Promise.reject(new Error("denied")))).toBe(false);
    expect(model.problem).toContain("couldn't read the clipboard");

    expect(await model.pasteClipboard(async () => `  ${FIXTURE_CONNECT_URI}\n`)).toBe(true);
    expect(model.text).toBe(FIXTURE_CONNECT_URI);
    expect(model.problem).toBeNull();
    expect(model.canSubmit).toBe(true);

    expect(await model.submit()).toBe(true);
    expect(opened).toHaveBeenCalledOnce();
    expect(ui.get().appConnect).toEqual({ linkId: CONNECT_LINKS.ok, returnsTo: null });
  });

  it("shows an inline error and keeps the sheet open on an invalid or non-connect link", async () => {
    const api = makeApi();
    const opened = vi.fn();
    const model = new ConnectEntryModel(api, "testnet", opened);

    model.setText("dash:yQ5k111111111111111111111111111111");
    expect(await model.submit()).toBe(false);
    expect(opened).not.toHaveBeenCalled();
    expect(model.problem).toContain("dashpay://connect");

    model.setText("dashpay://connect?broken=1");
    expect(model.problem).toBeNull();
    expect(await model.submit()).toBe(false);
    expect(opened).not.toHaveBeenCalled();
    expect(model.problem).toContain("sign-in request can't be read");
  });

  it("scans a QR image file and routes the first valid connect link", async () => {
    const api = makeApi({
      scanQrFile: vi.fn(async () => ["dash:yQ5k111111111111111111111111111111", FIXTURE_CONNECT_URI]),
    });
    const opened = vi.fn();
    const model = new ConnectEntryModel(api, "testnet", opened);

    await model.openImage();
    expect(opened).toHaveBeenCalledOnce();
    expect(model.problem).toBeNull();
    expect(ui.get().appConnect).toEqual({ linkId: CONNECT_LINKS.ok, returnsTo: null });
  });

  it("routes the camera's codes as an image's: the first connect link opens, anything else is refused", async () => {
    const api = makeApi();
    const opened = vi.fn();
    const model = new ConnectEntryModel(api, "testnet", opened);
    await model.codes(["https://example.com"]);
    expect(opened).not.toHaveBeenCalled();
    expect(model.problem).toContain("No app sign-in link");
    await model.codes(["dash:yQ5k111111111111111111111111111111", FIXTURE_CONNECT_URI]);
    expect(api.routeLink).toHaveBeenLastCalledWith("testnet", FIXTURE_CONNECT_URI);
    expect(opened).toHaveBeenCalledOnce();
    expect(model.problem).toBeNull();
    expect(api.scanQrImage).not.toHaveBeenCalled();
  });

  it("reports QR errors cleanly without closing the sheet", async () => {
    const opened = vi.fn();

    const nonConnect = new ConnectEntryModel(makeApi({ scanQrFile: vi.fn(async () => ["https://example.com"]) }), "testnet", opened);
    await nonConnect.openImage();
    expect(nonConnect.problem).toContain("No app sign-in link");

    const invalidConnect = new ConnectEntryModel(makeApi({ scanQrFile: vi.fn(async () => ["dashpay://connect?broken=1"]) }), "testnet", opened);
    await invalidConnect.openImage();
    expect(invalidConnect.problem).toContain("sign-in request can't be read");

    const noQr = new ConnectEntryModel(makeApi({ scanQrFile: vi.fn(async () => Promise.reject(appError("app.no_qr_code"))) }), "testnet", opened);
    await noQr.openImage();
    expect(noQr.problem).toContain("QR code");

    const tooBig = new ConnectEntryModel(makeApi(), "testnet", opened);
    await tooBig.imageFile({ size: MAX_IMAGE_BYTES + 1, arrayBuffer: async () => new ArrayBuffer(0) });
    expect(tooBig.problem).toContain("too large");

    const cancelled = new ConnectEntryModel(makeApi({ scanQrFile: vi.fn(async () => null) }), "testnet", opened);
    await cancelled.openImage();
    expect(cancelled.problem).toBeNull();
    expect(opened).not.toHaveBeenCalled();
  });

  it("cancels an in-flight screen scan on cancelScreen and dispose", async () => {
    let release!: (v: string[] | null) => void;
    const api = makeApi({
      scanQrScreen: vi.fn(() => new Promise<string[] | null>((r) => (release = r))),
    });
    const opened = vi.fn();
    const model = new ConnectEntryModel(api, "testnet", opened);

    const pending = model.screen();
    expect(model.scan).toBe("capturing");
    model.cancelScreen();
    expect(model.scan).toBe("idle");
    expect(api.cancelScreenScan).toHaveBeenCalledOnce();
    release([FIXTURE_CONNECT_URI]);
    await pending;
    expect(opened).not.toHaveBeenCalled();

    const pending2 = model.screen();
    model.dispose();
    expect(api.cancelScreenScan).toHaveBeenCalledTimes(2);
    release([FIXTURE_CONNECT_URI]);
    await pending2;
    expect(opened).not.toHaveBeenCalled();
  });
});

describe("Connect an app entry points and sheet rendering", () => {
  const identity = {
    identity: "4EfA9Jrvv3nnCFdSf7fad59851iiTRZ6Wcu6YVJ4iSeF",
    index: 0,
    names: ["alice"],
    mainName: "alice",
    namesUpdating: false,
    namesCheck: null,
    isMain: true,
    balance: "100000000",
    profile: null,
  } as IdentitySummary;
  const network: NetworkInfo = { kind: "testnet", dirName: "testnet", unitName: "tDASH" };

  it("renders a visible Connect an app entry on DashPay (My profile)", () => {
    const html = renderToStaticMarkup(
      createElement(BackendContext.Provider, { value: {} as Backend }, createElement(ProfileHeader, { main: identity, contest: null, walletId: "w", network: "testnet", onEdit: () => undefined })),
    );
    expect(html).toMatch(/data-testid="profile-connect-app"[^>]*>Connect an app</);
    expect(html).not.toContain('data-testid="connect-app-sheet"');
  });

  it("renders a visible Connect an app entry in Settings > Connected Apps", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const html = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client },
        createElement(
          BackendContext.Provider,
          { value: { appConnectList: async () => ({ identity: identity.identity, apps: [], blockTimeMs: 0 }) } as unknown as Backend },
          createElement(ConnectedAppsCard, { walletId: "w", network, identity }),
        ),
      ),
    );
    expect(html).toMatch(/data-testid="connected-apps-connect"[^>]*>Connect an app</);
    expect(html).not.toContain('data-testid="connect-app-sheet"');
  });

  it("renders the Connect an app sheet with link field, Paste button, QR scan controls, and no-return note", () => {
    const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const html = renderToStaticMarkup(
      createElement(
        QueryClientProvider,
        { client },
        createElement(
          BackendContext.Provider,
          { value: makeApi() as unknown as Backend },
          createElement(ConnectAppSheet, { network: "testnet", onClose: () => undefined }),
        ),
      ),
    );
    expect(html).toContain('data-testid="connect-app-sheet"');
    expect(html).toContain('data-testid="connect-app-input"');
    expect(html).toMatch(/data-testid="connect-app-paste"[^>]*aria-label="Paste"[^>]*><svg class="paste-glyph"/);
    // Node's navigator has no mediaDevices: no camera button (components/qrSources.test.ts has it).
    expect(html).not.toContain('data-testid="connect-app-scan-camera"');
    expect(html).toMatch(/data-testid="connect-app-scan-screen"[^>]*>.*?Screen</);
    expect(html).toMatch(/data-testid="connect-app-scan-image"[^>]*>.*?Image</);
    expect(html).toContain('data-testid="connect-app-no-return"');
    expect(html).toContain("switch back to the app yourself");
  });
});
