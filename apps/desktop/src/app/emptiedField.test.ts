import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { QueryClient } from "@tanstack/react-query";
import { closeWalletGate, resetWalletGate } from "../api/lockGate";
import { useEmptied } from "./emptiedField";

// Fields for a recovery phrase or a key are emptied when the app locks.
describe("useEmptied", () => {
  const noop = () => undefined;
  let ref: (el: HTMLInputElement | null) => void | (() => void);
  const own = { current: null as HTMLInputElement | null };
  let render: (value: string | undefined) => Promise<void>;
  let unmount: () => Promise<void>;
  const field = (value: string) =>
    {
    const heard = new Set<() => void>();
    const el = { value, defaultValue: value, selectionStart: 2, selectionEnd: 4, selectionDirection: "backward", scrollTop: 0, setSelectionRange: vi.fn(), addEventListener: (_: string, f: () => void) => heard.add(f), removeEventListener: (_: string, f: () => void) => heard.delete(f), scrollTo: (top: number) => ((el.scrollTop = top), heard.forEach((f) => f())) };
    return el as unknown as HTMLInputElement;
  };

  beforeEach(() => {
    vi.stubGlobal("window", { HTMLIFrameElement: class {} });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    const doc = { addEventListener: noop, removeEventListener: noop };
    const root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as HTMLElement);
    const View = ({ value }: { value: string | undefined }) => {
      ref = useEmptied<HTMLInputElement>(value, own);
      return null;
    };
    render = (value) => act(async () => root.render(createElement(View, { value })));
    unmount = () => act(async () => root.unmount());
  });
  afterEach(async () => {
    await unmount();
    vi.unstubAllGlobals();
  });

  it("empties the field as it leaves the page, and the view's own ref with it", async () => {
    await render("typed text");
    const el = field("typed text");
    const leave = ref(el) as () => void;
    expect(own.current).toBe(el);
    leave();
    expect([el.value, el.defaultValue, own.current]).toEqual(["", "", null]);
  });

  it("shows the text again, with the cursor where it was, once a hidden page is back", async () => {
    await render("typed text");
    const el = field("typed text");
    const leave = ref(el) as () => void;
    (el as unknown as { scrollTo: (top: number) => void }).scrollTo(7);
    // Out of the document before its ref goes: it says 0 then.
    el.scrollTop = 0;
    leave();
    ref(el);
    await render("typed text");
    expect([el.value, el.scrollTop]).toEqual(["typed text", 7]);
    expect(el.setSelectionRange).toHaveBeenCalledExactlyOnceWith(2, 4, "backward");
  });

  it("the lock empties a hidden page's field, not one back on the page", async () => {
    resetWalletGate();
    await render("typed text");
    const [hidden, back] = [field("typed text"), field("typed text")];
    (ref(hidden) as () => void)();
    (ref(back) as () => void)();
    ref(back);
    hidden.value = back.value = "typed text";
    closeWalletGate(new QueryClient());
    await new Promise((done) => setTimeout(done));
    expect([hidden.value, back.value]).toEqual(["", "typed text"]);
    resetWalletGate(true);
  });

  it("leaves a field alone while it is on the page", async () => {
    await render("typed");
    const el = field("typed t");
    ref(el);
    await render("typed");
    expect(el.value).toBe("typed t");
    expect(el.setSelectionRange).not.toHaveBeenCalled();
  });

  it("fills nothing into a field that holds its own text", async () => {
    await render(undefined);
    const el = field("own text");
    (ref(el) as () => void)();
    ref(el);
    await render(undefined);
    expect(el.value).toBe("");
  });
});

describe("the fields", () => {
  const src = join(import.meta.dirname, "..");
  const files = readdirSync(src, { recursive: true, encoding: "utf8" }).filter((f) => f.endsWith(".tsx") && !f.includes(".test."));
  const inputs = files.flatMap((f) => {
    const text = readFileSync(join(src, f), "utf8");
    return [...text.matchAll(/<(?:input|textarea)\b[^]*?\/>/g)].map(([tag]) => ({ f, tag, refs: [...text.matchAll(/const (\w+) = useEmptied\b/g)].map((m) => m[1]) }));
  });
  const emptied = ({ tag, refs }: (typeof inputs)[number]) => refs.some((r) => tag.includes(`ref={${r}}`));
  /** Given its ref by the lock screen, which has the field in a window. */
  const HANDED = "ref={unlock.field}";

  it("every hidden-text field is emptied", () => {
    const secret = inputs.filter(({ tag }) => /type=(?:"password"|\{visible \? "text" : "password"\})/.test(tag));
    expect(secret.length).toBeGreaterThan(18);
    expect(secret.filter((i) => !emptied(i) && !i.tag.includes(HANDED)).map((i) => i.f)).toEqual([]);
  });

  // A plain field belongs on this list when what is typed or pasted into it may be a recovery phrase, a key, a seed or a
  // PSBT, or a link that may hold a key. A field for an amount, an address, a name or a search does not.
  it("so is every plain field that takes a phrase, a key or a link that may hold one", () => {
    const ids = ["`${testId}-input`", '"settings-keys-text"', '"mn-import-keys-input"', '"claim-paste-field"', '"open-uri-input"', '"console-line"', '"psbt-paste"', '"walletconnect-uri"', '"connect-app-input"', '"add-contact-paste"'];
    for (const id of ids) {
      const found = inputs.filter(({ tag }) => tag.includes(`data-testid=${id.startsWith("`") ? `{${id}}` : id}`));
      expect(found.length, id).toBe(1);
      expect(found.every(emptied), id).toBe(true);
    }
  });
});
