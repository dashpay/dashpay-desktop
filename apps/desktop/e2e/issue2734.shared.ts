import type { Page } from "@playwright/test";
import { CONNECT_LINKS } from "./connect";
import { fixtureUrl } from "./helpers";
import { SIGN_LINKS, type SignOutcome } from "../src/fixture/sign";
import type { ConnectOutcome } from "../src/fixture/connect";

type LinkKind = "connect" | "sign";

const commandFor = (kind: LinkKind) => kind === "connect" ? "app_connect_sheet" : "app_sign_sheet";

export async function setNetworkReady(page: Page, ready: boolean) {
  await page.evaluate((isReady) => {
    const f = window.__dwFixture!;
    const phases = f.world.sync.phases.map((phase) => ({ ...phase, done: isReady || phase.phase === "headers" }));
    f.world.sync = {
      ...f.world.sync,
      caughtUp: isReady,
      activePhase: isReady ? null : "masternodes",
      phases,
    };
    f.emit({ kind: "sync", network: f.world.launch.network.dirName, status: f.world.sync });
  }, ready);
}

export async function failFirstPlatformRead(page: Page, kind: LinkKind) {
  await page.evaluate((command) => {
    const internals = (window as unknown as { __TAURI_INTERNALS__: { invoke: (name: string, args: unknown) => Promise<unknown> } }).__TAURI_INTERNALS__;
    const invoke = internals.invoke.bind(internals);
    let first = true;
    internals.invoke = ((name: string, args: unknown) => {
      if (name === command && first) {
        first = false;
        return Promise.reject({ code: "platform.context_unavailable", message: "temporary fixture failure", data: null });
      }
      return invoke(name, args);
    }) as typeof internals.invoke;
  }, commandFor(kind));
}

export async function openWaiting(page: Page, kind: LinkKind, outcome: ConnectOutcome | SignOutcome = "ok") {
  await page.goto(fixtureUrl("dashpay-registered", "light"));
  await page.getByTestId("hero").waitFor();
  await setNetworkReady(page, false);
  await failFirstPlatformRead(page, kind);
  await page.evaluate(({ kind: routeKind, linkId }) => {
    window.__dwFixture!.deliverLinks([{ kind: routeKind === "connect" ? "appConnect" : "appSign", linkId, returnsTo: "yappr.example" }]);
  }, { kind, linkId: kind === "connect" ? CONNECT_LINKS[outcome as ConnectOutcome] : SIGN_LINKS[outcome as SignOutcome] });
  await page.getByTestId(`${kind}-sheet`).waitFor();
  await expectLoading(page, kind);
}

export async function expectLoading(page: Page, kind: LinkKind) {
  await page.getByTestId(`${kind}-loading`).waitFor();
  await page.getByTestId(`${kind}-loading`).getByText("Waiting for the Dash network").waitFor();
}

export async function makeReadyAndExpectSheet(page: Page, kind: LinkKind) {
  await setNetworkReady(page, true);
  await page.locator(`[data-testid=${kind}-body][data-phase=sheet]`).waitFor();
}

export async function lockAndUnlock(page: Page) {
  await page.evaluate(() => window.__dwFixture!.shellCommand({ kind: "lock" }));
  await page.getByTestId("lock-field").waitFor();
  await page.getByTestId("lock-field").fill("demo");
  await page.getByTestId("lock-field").press("Enter");
  await page.getByTestId("lock-screen").waitFor({ state: "detached" });
}
