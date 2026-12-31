import { expect, test, type Page } from "./base";
import { openPhone } from "./phone";

// Holding a Home shortcut, or dragging one in the editor, ends as the finger lifts. That may make a click or not (a
// slow phone, a held or moved finger): one it makes must do nothing, and the person's next tap must always count.
// The events are sent in one go, so the next tap comes at once however slow the machine is.

type Lift = "click" | "no click";

/** `lands`: where the click of the lifted finger goes. */
async function holdShortcut(page: Page, lift: Lift, thenTap: string | null, lands = "shortcut-slot-2") {
  await page.evaluate(
    async ({ lift, thenTap, lands }) => {
      const at = (id: string) => document.querySelector(`[data-testid="${id}"]`)!;
      const touch = (el: Element, type: string, pointerId: number) => el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerType: "touch", isPrimary: true, pointerId, clientX: 9, clientY: 9 }));
      const click = (el: Element) => el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
      const tile = at("shortcut-receive");
      touch(tile, "pointerdown", 7);
      while (!document.querySelector('[data-testid="shortcut-slot-3"]')) await new Promise((r) => setTimeout(r, 20));
      touch(tile, "pointerup", 7);
      if (lift === "click") click(at(lands));
      if (!thenTap) return;
      touch(at(thenTap), "pointerdown", 8);
      touch(at(thenTap), "pointerup", 8);
      click(at(thenTap));
    },
    { lift, thenTap, lands },
  );
}

async function dragSlot(page: Page, lift: Lift, thenTap: string | null) {
  await page.evaluate(
    async ({ lift, thenTap }) => {
      const at = (id: string) => document.querySelector(`[data-testid="${id}"]`)!;
      const slot = at("shortcut-slot-0");
      const box = slot.getBoundingClientRect();
      const y = box.top + box.height / 2;
      const x = box.left + box.width / 2;
      const touch = (el: Element, type: string, pointerId: number, clientX: number) => el.dispatchEvent(new PointerEvent(type, { bubbles: true, cancelable: true, pointerType: "touch", isPrimary: true, pointerId, clientX, clientY: y }));
      const click = (el: Element) => el.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
      touch(slot, "pointerdown", 7, x);
      touch(slot, "pointermove", 7, x + box.width);
      touch(slot, "pointerup", 7, x + box.width);
      if (lift === "click") click(slot);
      if (!thenTap) return;
      touch(at(thenTap), "pointerdown", 8, x);
      touch(at(thenTap), "pointerup", 8, x);
      click(at(thenTap));
    },
    { lift, thenTap },
  );
}

const slot = (page: Page, i: number) => page.getByTestId(`shortcut-slot-${i}`);

for (const lift of ["no click", "click"] as const) {
  test(`after a held shortcut whose release makes ${lift}, the next tap counts`, async ({ page }) => {
    await openPhone(page);
    await page.getByTestId("shortcut-receive").waitFor();
    await holdShortcut(page, lift, "shortcut-slot-3");
    await expect(slot(page, 3)).toHaveAttribute("aria-checked", "true");
  });

  test(`after a dragged shortcut whose release makes ${lift}, the next tap counts`, async ({ page }) => {
    await openPhone(page);
    await page.getByTestId("shortcut-receive").waitFor();
    await holdShortcut(page, "click", null);
    await dragSlot(page, lift, "shortcut-slot-3");
    await expect(page.getByTestId("shortcut-card").locator(".shortcut-item").first()).toHaveAttribute("data-testid", "shortcut-send");
    await expect(slot(page, 3)).toHaveAttribute("aria-checked", "true");
  });
}

test("the click a release makes changes nothing: the held shortcut stays selected, then the dragged one", async ({ page }) => {
  await openPhone(page);
  await page.getByTestId("shortcut-receive").waitFor();
  await holdShortcut(page, "click", null);
  await expect(slot(page, 0)).toHaveAttribute("aria-checked", "true");
  await dragSlot(page, "click", null);
  await expect(page.getByTestId("shortcut-card").locator(".shortcut-item").first()).toHaveAttribute("data-testid", "shortcut-send");
  await expect(slot(page, 1)).toHaveAttribute("aria-checked", "true");
});

test("a held shortcut opens the editor alone, also when the click lands on the shortcut itself", async ({ page }) => {
  await openPhone(page);
  await page.getByTestId("shortcut-receive").waitFor();
  await holdShortcut(page, "click", null, "shortcut-receive");
  await page.waitForTimeout(700);
  await expect(page.getByTestId("shortcut-editor")).toBeVisible();
  await expect(page.locator('[data-testid^="receive"]')).toHaveCount(0);
  await page.getByTestId("shortcut-editor-done").tap();
  await expect(page.getByTestId("shortcut-editor")).toHaveCount(0);
  await page.getByTestId("shortcut-receive").tap();
  await expect(page.locator('[data-testid^="receive"]').first()).toBeVisible();
});
