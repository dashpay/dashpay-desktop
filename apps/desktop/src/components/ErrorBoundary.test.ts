import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_PREFS, ui } from "../app/ui";
import {
  ErrorBoundary,
  formatErrorDetails,
  handleCaughtError,
  handleRecoverableError,
  InlineErrorFallback,
  PopoverErrorFallback,
  reportRenderError,
  resetKeysChanged,
  RootErrorFallback,
  ScreenErrorFallback,
  SheetErrorFallback,
} from "./ErrorBoundary";

const choose = (language: string | null) => ui.set({ prefs: { ...DEFAULT_PREFS, language } });
afterEach(() => {
  choose(null);
  vi.restoreAllMocks();
});

describe("ErrorBoundary redacted diagnostics", () => {
  it("formats allowlisted Error kinds and bounded component frames while dropping all writable Error.stack text, messages, paths and URLs", () => {
    const secret = "abandon ability able about above absent XySecretDashAddr123";
    const err = new TypeError(`Cannot read properties of null: ${secret}\n    at leakedFrame (secret.js:1:1)`);
    err.stack = [
      `TypeError: Cannot read properties of null: ${secret}`,
      `    at leakedFrame (secret.js:1:1)`,
      ...Array.from({ length: 25 }, (_, i) => `    at frame${i} (http://127.0.0.1:4173/assets/index-${i}.js?token=secretToken${i}:10${i}:5)`),
      `    at renderRow (file:///Users/alice/private-wallet/src/Transactions.tsx:45:12)`,
    ].join("\n");
    const comp = Array.from({ length: 20 }, (_, i) => `    at Comp${i} (http://localhost:5173/src/private/Comp${i}.tsx:12:4)`).join("\n");
    const details = formatErrorDetails("screen:activity", err, comp);

    expect(details).toContain("Scope: screen:activity");
    expect(details).toContain("Error: TypeError");
    expect(details).toContain("Component stack:");
    expect(details).toContain("at Comp0");
    expect(details).toContain("at Comp11");
    expect(details).not.toContain("Comp12");

    // Zero leakage of writable Error.stack basenames/positions/functions, raw error messages, secrets, origins, or filesystem paths.
    expect(details).not.toContain("Stack:");
    expect(details).not.toContain("index-0.js");
    expect(details).not.toContain("frame0");
    expect(details).not.toContain("100:5");
    expect(details).not.toContain("Transactions.tsx");
    expect(details).not.toContain("abandon");
    expect(details).not.toContain("XySecretDashAddr123");
    expect(details).not.toContain("Cannot read properties");
    expect(details).not.toContain("leakedFrame");
    expect(details).not.toContain("secretToken");
    expect(details).not.toContain("127.0.0.1");
    expect(details).not.toContain("/Users/alice");
    expect(details).not.toContain("localhost:5173");
  });

  it("redacts arbitrary thrown strings, non-allowlisted custom Error names, writable Error.stack payloads and opaque component tokens", () => {
    expect(formatErrorDetails("app", "twelve secret recovery words")).toBe("Scope: app\nError: Non-Error throw");
    expect(formatErrorDetails("app", { secret: "twelve words" })).toBe("Scope: app\nError: Non-Error throw");

    const custom = new Error("user@example.com balance 123 DASH");
    custom.name = "SecretCustomErrorName";
    custom.stack = "SecretCustomErrorName: user@example.com balance 123 DASH\nrenderRow@tauri://localhost/assets/wallet-derived-name.js:77:9";
    const formatted = formatErrorDetails("sheet:txDetail", custom);
    expect(formatted).toBe("Scope: sheet:txDetail\nError: Error");
    expect(formatted).not.toContain("SecretCustomErrorName");
    expect(formatted).not.toContain("wallet-derived-name.js");
    expect(formatted).not.toContain("77:9");
    expect(formatted).not.toContain("user@example.com");
    expect(formatted).not.toContain("123 DASH");
    expect(formatted).not.toContain("tauri://");

    // Unknown or unsafe scope characters collapse to "unknown".
    expect(formatErrorDetails("screen:bad scope/secret?x=1", "boom")).toBe("Scope: unknown\nError: Non-Error throw");

    // Writable Error.stack basenames, positions and address/identity tokens never reach formatted details.
    const smuggled = new Error("hidden");
    const addr = "Xs6DNcUzKPYSvDDxpwFdDpGk4kNqhnUQ1T";
    const ident = "5YpprwnerMk2Lq9XzDhcP4fT11111111111111111111";
    smuggled.stack = [
      "Error: hidden",
      `    at ${addr} (index.js:12:3)`,
      `    at fn (${ident}.js:4:5)`,
      `    at normalFn (wallet-secret.js:99:8)`,
      `    at normalFn (wallet.dat:1:1)`,
    ].join("\n");
    const safe = formatErrorDetails("screen:pay", smuggled, `\n    at ${addr}\n    at PayForm`);
    expect(safe).toBe("Scope: screen:pay\nError: Error\n\nComponent stack:\n    at PayForm");
    expect(safe).not.toContain(addr);
    expect(safe).not.toContain(ident);
    expect(safe).not.toContain("wallet-secret.js");
    expect(safe).not.toContain("wallet.dat");
    expect(safe).not.toContain("99:8");
  });

  it("logs redacted details through console.error and routes React 19 onCaughtError without raw dumps or duplicates", () => {
    const spy = vi.spyOn(console, "error").mockImplementation(() => undefined);
    const err = new RangeError("secret balance 42.5 DASH");
    err.stack = "RangeError: secret balance 42.5 DASH\n    at PayForm (http://127.0.0.1:4173/assets/pay.js?k=v:9:3)";

    reportRenderError("screen:pay", err, { componentStack: "\n    at PayPage (http://127.0.0.1:4173/src/Pay.tsx:1:1)" });
    expect(spy).toHaveBeenCalledTimes(1);
    const logged = String(spy.mock.calls[0]?.[0] ?? "");
    expect(logged).toContain("[dashpay] render error (screen:pay)");
    expect(logged).toContain("Error: RangeError");
    expect(logged).toContain("at PayPage");
    expect(logged).not.toContain("pay.js");
    expect(logged).not.toContain("9:3");
    expect(logged).not.toContain("secret balance");
    expect(logged).not.toContain("42.5");
    expect(logged).not.toContain("127.0.0.1");

    // onCaughtError suppresses duplicate logging for our own ErrorBoundary instances.
    const ownBoundary = new ErrorBoundary({ scope: "screen:pay", fallback: () => null, children: null });
    handleCaughtError(err, { componentStack: "\n    at PayPage", errorBoundary: ownBoundary });
    expect(spy).toHaveBeenCalledTimes(1);

    // Any other boundary still logs through the redacted path rather than React's raw default.
    handleCaughtError("secret raw throw", { componentStack: "\n    at OtherComp", errorBoundary: {} });
    expect(spy).toHaveBeenCalledTimes(2);
    const otherLogged = String(spy.mock.calls[1]?.[0] ?? "");
    expect(otherLogged).toContain("[dashpay] render error (caught)");
    expect(otherLogged).toContain("Error: Non-Error throw");
    expect(otherLogged).not.toContain("secret raw throw");

    // React 19 onRecoverableError logs redacted without exposing error.message or error.cause.
    const cause = new TypeError("secret recovery phrase XyAddrCause");
    const recoverable = new Error("Hydration mismatch with secret balance", { cause });
    handleRecoverableError(recoverable, { componentStack: "\n    at WalletChrome (http://127.0.0.1:4173/App.tsx:10:1)" });
    expect(spy).toHaveBeenCalledTimes(3);
    const recLogged = String(spy.mock.calls[2]?.[0] ?? "");
    expect(recLogged).toContain("[dashpay] render error (recoverable)");
    expect(recLogged).toContain("Error: Error");
    expect(recLogged).toContain("at WalletChrome");
    expect(recLogged).not.toContain("secret recovery phrase");
    expect(recLogged).not.toContain("XyAddrCause");
    expect(recLogged).not.toContain("secret balance");
    expect(recLogged).not.toContain("127.0.0.1");
  });

  it("never throws when formatting errors with throwing getters or revoked Proxies", () => {
    const hostile = new Error("hidden");
    Object.defineProperty(hostile, "name", {
      get() {
        throw new Error("name getter boom");
      },
    });
    Object.defineProperty(hostile, "message", {
      get() {
        throw new Error("message getter boom");
      },
    });
    Object.defineProperty(hostile, "stack", {
      get() {
        throw new Error("stack getter boom");
      },
    });
    expect(formatErrorDetails("screen:activity", hostile)).toBe("Scope: screen:activity\nError: Error");

    const { proxy, revoke } = Proxy.revocable({}, {});
    revoke();
    expect(formatErrorDetails("app", proxy)).toBe("Scope: app\nError: Non-Error throw");

    // Rendering fallbacks with hostile errors succeeds instead of crashing the fallback itself.
    const html = renderToStaticMarkup(
      createElement(ScreenErrorFallback, {
        scope: "screen:activity",
        error: hostile,
        componentStack: null,
        onReload: () => {},
      }),
    );
    expect(html).toContain("Something went wrong on this screen");
    expect(html).not.toContain("getter boom");
  });

  it("detects resetKeys changes using Object.is", () => {
    const same = ["home", "w1"] as const;
    expect(resetKeysChanged(same, same)).toBe(false);
    expect(resetKeysChanged(["home", "w1"], ["home", "w1"])).toBe(false);
    expect(resetKeysChanged([Number.NaN], [Number.NaN])).toBe(false);
    expect(resetKeysChanged(["home", "w1"], ["activity", "w1"])).toBe(true);
    expect(resetKeysChanged(["home"], ["home", "w1"])).toBe(true);
    expect(resetKeysChanged(undefined, ["home"])).toBe(true);
    expect(resetKeysChanged(undefined, undefined)).toBe(false);
  });

  it("captures errors in getDerivedStateFromError and resets when resetKeys change", () => {
    const boom = new Error("render boom");
    const nextState = ErrorBoundary.getDerivedStateFromError(boom);
    expect(nextState).toEqual({ caught: { error: boom, componentStack: null } });

    const onError = vi.fn();
    const onAutoReset = vi.fn();
    const boundary = new ErrorBoundary({
      scope: "screen:activity",
      resetKeys: ["activity", "w1"],
      onAutoReset,
      fallback: () => null,
      onError,
      children: null,
    });
    const updates: unknown[] = [];
    boundary.state = nextState;
    boundary.setState = ((updater: unknown) => {
      updates.push(updater);
      const patch = typeof updater === "function" ? updater(boundary.state) : updater;
      boundary.state = { ...boundary.state, ...patch };
    }) as typeof boundary.setState;

    boundary.componentDidCatch(boom, { componentStack: "\n    at Transactions" });
    expect(onError).toHaveBeenCalledWith(boom, { componentStack: "\n    at Transactions" });
    expect(boundary.state.caught?.componentStack).toBe("\n    at Transactions");

    // Unchanged resetKeys leave the caught error in place.
    boundary.componentDidUpdate({ ...boundary.props, resetKeys: ["activity", "w1"] });
    expect(boundary.state.caught).not.toBeNull();
    expect(onAutoReset).not.toHaveBeenCalled();

    // Navigating to a different route clears the caught error automatically and runs onAutoReset.
    const prevProps = boundary.props;
    (boundary as { props: typeof prevProps }).props = { ...prevProps, resetKeys: ["home", "w1"] };
    boundary.componentDidUpdate(prevProps);
    expect(boundary.state.caught).toBeNull();
    expect(onAutoReset).toHaveBeenCalledTimes(1);
    expect(updates.length).toBeGreaterThanOrEqual(2);
  });
});

describe("ErrorBoundary fallbacks", () => {
  it("renders narrowed screen, sheet, popover and root copy without blanket funds claims or raw error messages", () => {
    const err = new TypeError("secret raw message XyAddr");
    const screenHtml = renderToStaticMarkup(
      createElement(ScreenErrorFallback, {
        scope: "screen:activity",
        error: err,
        componentStack: null,
        onReload: () => {},
        onGoHome: () => {},
      }),
    );
    expect(screenHtml).toContain("Something went wrong on this screen");
    expect(screenHtml).toContain("Anything already started keeps running");
    expect(screenHtml).not.toContain("Your wallet and funds are not affected");
    expect(screenHtml).not.toContain("secret raw message");
    expect(screenHtml).not.toMatch(/\bcredits\b/i);
    expect(screenHtml).toContain("Reload screen");
    expect(screenHtml).toContain("Go to Home");
    expect(screenHtml).toContain("Copy details");
    expect(screenHtml).toContain("Technical details");
    expect(screenHtml).toContain("Scope: screen:activity");
    expect(screenHtml).toContain("Error: TypeError");

    const sheetHtml = renderToStaticMarkup(
      createElement(SheetErrorFallback, {
        scope: "sheet:txDetail",
        error: err,
        componentStack: null,
        onReload: () => {},
        onClose: () => {},
      }),
    );
    expect(sheetHtml).toContain("Could not display this panel");
    expect(sheetHtml).toContain("Try again or close it.");
    expect(sheetHtml).not.toContain("Your wallet and funds are not affected");
    expect(sheetHtml).toContain("Try again");
    expect(sheetHtml).toContain("Close");

    // Non-closable sheet fallback (onboarding / in-flight App Connect) omits Close and the close instruction, and preserves inert.
    const nonClosableHtml = renderToStaticMarkup(
      createElement(SheetErrorFallback, {
        scope: "sheet:onboarding",
        error: err,
        componentStack: null,
        onReload: () => {},
        onClose: null,
        inert: true,
      }),
    );
    expect(nonClosableHtml).toContain("Anything already started keeps running. Try again.");
    expect(nonClosableHtml).not.toContain("or close it");
    expect(nonClosableHtml).not.toContain('data-testid="sheet-error-close"');
    expect(nonClosableHtml).toContain('class="sheet-scrim" inert=""');

    // Notifications popover fallback preserves the positioned, labelled dialog matching aria-controls.
    const popoverHtml = renderToStaticMarkup(
      createElement(PopoverErrorFallback, {
        id: "bell-panel-42",
        title: "Notifications",
        scope: "popover:notifications",
        error: err,
        componentStack: null,
        onReload: () => {},
        onClose: () => {},
      }),
    );
    expect(popoverHtml).toContain('class="bell-popover card-l1"');
    expect(popoverHtml).toContain('id="bell-panel-42"');
    expect(popoverHtml).toContain('role="dialog"');
    expect(popoverHtml).toContain('aria-labelledby="bell-panel-42-title"');
    expect(popoverHtml).toContain("Notifications");
    expect(popoverHtml).toContain("Could not display this panel");

    const inlineHtml = renderToStaticMarkup(
      createElement(InlineErrorFallback, {
        scope: "popover:notifications",
        error: err,
        componentStack: null,
        onReload: () => {},
        onClose: () => {},
      }),
    );
    expect(inlineHtml).toContain("Could not display this panel");

    // Busy non-closable sheet fallback can offer Reload window, never Close.
    const busyHtml = renderToStaticMarkup(
      createElement(SheetErrorFallback, {
        scope: "sheet:appConnect",
        error: err,
        componentStack: null,
        onReload: () => {},
        onClose: null,
        onReloadWindow: () => {},
      }),
    );
    expect(busyHtml).toContain('data-testid="sheet-error-reload-window"');
    expect(busyHtml).toContain("Reload window");
    expect(busyHtml).not.toContain('data-testid="sheet-error-close"');

    const rootHtml = renderToStaticMarkup(
      createElement(RootErrorFallback, {
        scope: "app",
        error: err,
        componentStack: null,
        lockError: "Could not lock: engine busy",
        onRetry: () => {},
        onReloadWindow: () => {},
      }),
    );
    expect(rootHtml).toContain("Something went wrong");
    expect(rootHtml).toContain("Could not lock: engine busy");
    expect(rootHtml).toContain('data-testid="app-error-lock-failed"');
    expect(rootHtml).toContain("Anything already started keeps running");
    expect(rootHtml).not.toContain("Your wallet and funds are not affected");
    expect(rootHtml).not.toMatch(/\bcredits\b/i);
    expect(rootHtml).toContain("Reload window");
    expect(rootHtml).toContain("Try again");
    expect(rootHtml).toContain("Copy details");
  });

  it("localizes error boundary copy under en-XA and isolates English fallback in ar", () => {
    const err = new Error("boom");
    choose("en-XA");
    const pseudo = renderToStaticMarkup(
      createElement(ScreenErrorFallback, {
        scope: "screen:pay",
        error: err,
        componentStack: null,
        onReload: () => {},
        onGoHome: () => {},
      }),
    );
    expect(pseudo).toMatch(/<h1[^>]*>⟦[^<]+⟧<\/h1>/);
    expect(pseudo).not.toContain(">Reload screen<");
    expect(pseudo).not.toContain(">Go to Home<");

    choose("ar");
    const ar = renderToStaticMarkup(
      createElement(ScreenErrorFallback, {
        scope: "screen:pay",
        error: err,
        componentStack: null,
        onReload: () => {},
        onGoHome: () => {},
      }),
    );
    expect(ar).toContain("\u2066Something went wrong on this screen\u2069");
  });
});
