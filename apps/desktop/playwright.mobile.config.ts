import { defineConfig, devices } from "@playwright/test";

// The compact (phone) layout on the fixture backend: the same build as playwright.config.ts, in a
// phone's viewport with touch, in WebKit (close to iOS's WKWebView) and Chromium (Android's
// WebView), at the two phone sizes the layout is held to. Specs live in e2e/mobile.
const port = Number(process.env.DW_E2E_PORT ?? 1420);
const phone = { isMobile: true, hasTouch: true, deviceScaleFactor: 2, locale: "en-US" };
export default defineConfig({
  testDir: "e2e/mobile",
  outputDir: "test-results-mobile",
  fullyParallel: true,
  workers: Number(process.env.DW_WORKERS ?? 4),
  reporter: [["list"]],
  webServer: { command: `pnpm exec vite preview --mode fixture --port ${port} --strictPort`, port, reuseExistingServer: !process.env.CI },
  use: { baseURL: `http://localhost:${port}` },
  projects: [
    { name: "iphone-webkit", use: { ...devices["iPhone 14"], ...phone, browserName: "webkit", viewport: { width: 390, height: 844 } } },
    { name: "android-chromium", use: { ...devices["Pixel 7"], ...phone, browserName: "chromium", viewport: { width: 360, height: 740 } } },
    { name: "iphone-chromium", use: { ...phone, browserName: "chromium", viewport: { width: 390, height: 844 }, userAgent: devices["iPhone 14"].userAgent } },
  ],
});
