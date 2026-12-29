import { afterEach, describe, expect, it, vi } from "vitest";

const layout = vi.hoisted(() => ({ value: "compact" as "compact" | "regular" }));
vi.mock("./layout", async (original) => ({
  ...(await original<typeof import("./layout")>()),
  layoutClass: () => layout.value,
}));

import { leaveFinishedFlow, pageStack } from "./navigation";
import { navigate, ui } from "./ui";

afterEach(() => {
  layout.value = "compact";
  navigate("home");
});

describe("leaveFinishedFlow", () => {
  it("on a phone returns to the page Send was opened from", () => {
    navigate("contacts");
    navigate("pay");
    expect(pageStack()).toEqual(["contacts", "pay"]);
    leaveFinishedFlow();
    expect(ui.get().route).toBe("contacts");
  });

  it("from Home's action card returns Home, and from deeper pops one page", () => {
    navigate("pay");
    expect(pageStack()).toEqual(["home", "pay"]);
    leaveFinishedFlow();
    expect(ui.get().route).toBe("home");
    ui.set({ more: true });
    navigate("tools");
    navigate("pay");
    expect(pageStack()).toEqual(["more", "tools", "pay"]);
    leaveFinishedFlow();
    expect(ui.get().route).toBe("tools");
  });

  it("in a window keeps its page", () => {
    layout.value = "regular";
    navigate("pay");
    leaveFinishedFlow();
    expect(ui.get().route).toBe("pay");
  });
});
