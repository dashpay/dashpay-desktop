import { act, createElement } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, describe, expect, it, vi } from "vitest";
import { backKind, canGoBack, closeSubPage, goBack, nextStack, openSubPage, pageMark, pageStack, renameSubPage, subPageTitle, useBackSuspended } from "./navigation";
import { navigate, setLeaveGuard, ui } from "./ui";

afterEach(() => navigate("home"));

describe("nextStack", () => {
  it("starts over at a tab, pushes a page, and pops back to a page already open", () => {
    expect(nextStack(["home"], "activity")).toEqual(["activity"]);
    expect(nextStack(["home"], "pay")).toEqual(["home", "pay"]);
    expect(nextStack(["more", "settings", "tools"], "settings")).toEqual(["more", "settings"]);
    expect(nextStack(["more", "settings"], "more")).toEqual(["more"]);
  });
});

describe("goBack", () => {
  it("pops a page, then returns from another tab to Home, then has nothing to do", () => {
    ui.set({ more: true });
    navigate("settings", { settingsTab: "security" });
    expect(pageStack()).toEqual(["more", "settings"]);
    expect(backKind()).toBe("page");
    expect(goBack()).toBe(true);
    expect(backKind()).toBe("tab");
    expect(ui.get().more).toBe(true);
    expect(goBack()).toBe(true);
    expect(ui.get()).toMatchObject({ route: "home", more: false });
    expect(canGoBack()).toBe(false);
    expect(backKind()).toBeNull();
    expect(goBack()).toBe(false);
  });

  it("pops back to a page already on the stack", () => {
    navigate("pay");
    expect(pageStack()).toEqual(["home", "pay"]);
    navigate("receive");
    expect(pageStack()).toEqual(["home", "pay", "receive"]);
    goBack();
    expect(ui.get().route).toBe("pay");
  });

  it("asks a page holding unsaved work before back returns to More, and keeps it until agreed", () => {
    ui.set({ more: true });
    navigate("profile");
    const asked: string[] = [];
    let agree = () => {};
    const remove = setLeaveGuard((route, go) => {
      asked.push(route);
      agree = go;
      return true;
    });
    try {
      goBack();
      expect(asked).toEqual(["more"]);
      expect(ui.get()).toMatchObject({ route: "profile", more: false });
      expect(pageStack()).toEqual(["more", "profile"]);
      agree();
      expect(ui.get().more).toBe(true);
      expect(pageStack()).toEqual(["more"]);
    } finally {
      remove();
    }
  });
});

describe("sub-pages", () => {
  it("show the title of the last one open, keep their place when renamed, and leave none behind", () => {
    expect(subPageTitle()).toBeNull();
    const contact = openSubPage("Bob");
    const add = openSubPage("Add a new contact");
    expect(subPageTitle()).toBe("Add a new contact");
    renameSubPage(contact, "Carol");
    expect(subPageTitle()).toBe("Add a new contact");
    closeSubPage(add);
    expect(subPageTitle()).toBe("Carol");
    closeSubPage(contact);
    expect(subPageTitle()).toBeNull();
  });
});

describe("pageMark", () => {
  it("names the page, the same when it is back, and is covered while a screen covers the pages", async () => {
    ui.set({ more: true });
    const hub = pageMark();
    const list = openSubPage("Settings");
    const settingsList = pageMark();
    expect(settingsList).not.toBe(hub);
    navigate("settings", { settingsTab: "about" });
    const about = pageMark();
    expect(about).not.toBe(settingsList);
    expect(pageStack()).toEqual(["more", "settings"]);
    goBack();
    expect(pageMark()).toBe(settingsList);
    closeSubPage(list);
    expect(pageMark()).toBe(hub);
    const noop = () => {};
    vi.stubGlobal("window", { HTMLIFrameElement: class {} });
    vi.stubGlobal("IS_REACT_ACT_ENVIRONMENT", true);
    const doc = { addEventListener: noop, removeEventListener: noop };
    const root = createRoot({ nodeType: 1, tagName: "DIV", textContent: "", ownerDocument: doc, addEventListener: noop, removeEventListener: noop } as unknown as Element);
    function Cover() {
      useBackSuspended(true);
      return null;
    }
    try {
      await act(async () => root.render(createElement(Cover)));
      expect(pageMark()).toBe("covered");
      await act(async () => root.unmount());
      expect(pageMark()).toBe(hub);
    } finally {
      vi.unstubAllGlobals();
    }
  });
});
