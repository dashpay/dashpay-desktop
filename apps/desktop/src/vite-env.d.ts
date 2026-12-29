/// <reference types="vite/client" />

/** True in fixture builds (`vite dev`, `vite build --mode fixture`, vitest): the fixture
 * backend (src/fixture) is bundled. False in `vite build`, the app's production renderer. */
declare const __DW_FIXTURES__: boolean;

/** The renderer's commit (short), for About; empty in fixture builds and outside a git checkout. */
declare const __DW_COMMIT__: string;

interface Window {
  /** The installed fixture backend, for Playwright (fixture builds only). */
  __dwFixture?: import("./fixture").FixtureHandle;
  /** public/webview-floor.js found this phone's web view too old for the bundle. */
  __dwOldWebView?: boolean;
}
