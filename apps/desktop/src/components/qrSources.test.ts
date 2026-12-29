// QrSources: Camera, Screen and Image as one group of equal buttons. The camera shows only where the
// web view has getUserMedia, Screen only where the OS has a region picker, and Camera is filled only
// on a screen whose task is scanning.

import { createElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import { QrSources, type QrSourcesProps } from "./qrSources";

afterEach(() => vi.unstubAllGlobals());

const TEST_IDS = { camera: "q-camera", screen: "q-screen", screenCancel: "q-screen-cancel", image: "q-image" };
const render = (over: Partial<QrSourcesProps> = {}) =>
  renderToStaticMarkup(
    createElement(QrSources, {
      testIds: TEST_IDS,
      onCodes: () => undefined,
      onImage: () => undefined,
      screen: { capturing: false, onScan: () => undefined, onCancel: () => undefined },
      ...over,
    }),
  );
const buttons = (html: string) => [...html.matchAll(/<button[^>]*data-testid="([^"]+)"[^>]*class="([^"]*)"|<button[^>]*class="([^"]*)"[^>]*data-testid="([^"]+)"/g)].map((m) => ({ id: m[1] ?? m[4], cls: m[2] ?? m[3] }));
const withCamera = () => vi.stubGlobal("navigator", { userAgent: "test", mediaDevices: { getUserMedia: async () => ({}), enumerateDevices: async () => [] } });

describe("QrSources", () => {
  it("leaves the camera out where the web view has no getUserMedia", () => {
    vi.stubGlobal("navigator", { userAgent: "test" });
    expect(buttons(render()).map((b) => b.id)).toEqual(["q-screen", "q-image"]);
    vi.stubGlobal("navigator", { userAgent: "test", mediaDevices: { enumerateDevices: async () => [] } });
    expect(buttons(render()).map((b) => b.id)).toEqual(["q-screen", "q-image"]);
  });

  it("puts Camera first, as a group of three equal buttons with icons and one-line labels", () => {
    withCamera();
    const html = render();
    expect(html).toContain('role="group" aria-label="Scan a QR code"');
    expect(buttons(html).map((b) => b.id)).toEqual(["q-camera", "q-screen", "q-image"]);
    expect(buttons(html).every((b) => b.cls.includes("dash-button-tintedBlue") && b.cls.includes("dash-button-small"))).toBe(true);
    expect(html.match(/class="qr-source-icon"/g)).toHaveLength(3);
    expect([...html.matchAll(/class="qr-source-label">([^<]+)</g)].map((m) => m[1])).toEqual(["Camera", "Screen", "Image"]);
  });

  it("fills Camera only where scanning is the screen's task, and only once it knows a camera is there", () => {
    const filled = (html: string) => buttons(html).map((b) => b.cls.includes("dash-button-filledBlue"));
    const settling = (html: string) => /class="qr-sources[^"]* is-settling"/.test(html);
    // A system that cannot list its cameras: Camera is filled at once.
    vi.stubGlobal("navigator", { userAgent: "test", mediaDevices: { getUserMedia: async () => ({}) } });
    expect(filled(render({ primary: true }))).toEqual([true, false, false]);
    expect(settling(render({ primary: true }))).toBe(false);
    // Still asked: the group keeps its room, unseen, with Camera not filled.
    withCamera();
    expect(filled(render({ primary: true }))).toEqual([false, false, false]);
    expect(settling(render({ primary: true }))).toBe(true);
    expect(filled(render())).toEqual([false, false, false]);
    expect(settling(render())).toBe(false);
    // The region picker still asked about holds the group too.
    expect(settling(render({ screenPending: true }))).toBe(true);
  });

  it("has no Screen where the OS has no picker; a pick under way turns Screen into Cancel, which stays enabled", () => {
    withCamera();
    expect(buttons(render({ screen: null })).map((b) => b.id)).toEqual(["q-camera", "q-image"]);
    const html = render({ disabled: true, screen: { capturing: true, onScan: () => undefined, onCancel: () => undefined } });
    expect(buttons(html).map((b) => b.id)).toEqual(["q-camera", "q-screen-cancel", "q-image"]);
    expect(html).toMatch(/<button[^>]*data-testid="q-screen-cancel"(?![^>]*disabled)[^>]*>/);
    expect(html).toMatch(/<button[^>]*disabled=""[^>]*data-testid="q-camera"|<button[^>]*data-testid="q-camera"[^>]*disabled=""/);
  });
});
