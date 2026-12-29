import { describe, expect, it, vi } from "vitest";

const layout = { value: "compact" };
vi.mock("../../app/layout", async (original) => ({ ...(await original<typeof import("../../app/layout")>()), layoutClass: () => layout.value }));

const { generalMoreTab } = await import("./General");

// Gift cards' and Edit profile's "Open Settings" go to the page holding General's later cards
// (gift-card sellers, privacy): Advanced on a phone, General in a window.
describe("generalMoreTab", () => {
  it("is Advanced on a phone and General in a window", () => {
    layout.value = "compact";
    expect(generalMoreTab()).toBe("advanced");
    layout.value = "regular";
    expect(generalMoreTab()).toBe("general");
  });
});
