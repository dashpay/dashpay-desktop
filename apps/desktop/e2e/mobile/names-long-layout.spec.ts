import { expect, test, type Page } from "./base";
import { FIXTURE_NOW } from "../../src/fixture/wallet";
import { fromMore, openPhone, settle } from "./phone";

// Issue #597: a 63-character unhyphenated DPNS contender spelling must keep the shortened identity
// visible, keep every masternode label readable (at least one word per line), keep Vote/Cancel and
// title/close free of overlap or clipping, and never overflow its row across narrow/wide phone
// widths, text scales, and LTR/RTL directions.

const ID_1 = "8ZtWrmgDwJHJnwyoNNsCs5CbE5LedD8eKzmTzpRzR97P";
const LONG_NAME = "dashpaycommunitytreasurygovernanceusernameproposalexample123456";

const WIDTHS = [320, 390, 430] as const;
const SCALES = [1, 1.3] as const;
const DIRS = [
  { name: "LTR", lang: "en", dir: "ltr" },
  { name: "RTL", lang: "ar", dir: "rtl" },
] as const;

async function openLongNames(page: Page, width: number, scale: number, lang: string) {
  await page.setViewportSize({ width, height: width <= 320 ? 667 : 844 });
  await page.clock.setFixedTime(FIXTURE_NOW);
  const extra = `&lang=${lang}${scale === 1 ? "" : `&textScale=${scale}`}`;
  await openPhone(page, "names", "light", extra);
  await page.evaluate(
    ({ label, id }) => {
      const names = window.__dwFixture!.world.governance.names.names;
      const first = names.contests[0];
      first.label = label;
      first.contenders[0].name = label;
      for (const v of names.voters) {
        v.current = [{ label, choice: { kind: "towardsIdentity", identity: id }, votesUsed: 1 }];
      }
    },
    { label: LONG_NAME, id: ID_1 },
  );
  await fromMore(page, "masternodes");
  await page.getByTestId("page-masternodes").waitFor();
  await page.getByTestId("masternodes-tabs-names").tap();
  await page.getByTestId(`name-row-${LONG_NAME}`).waitFor();
  await settle(page);
}

for (const width of WIDTHS) {
  for (const scale of SCALES) {
    for (const { name: dirName, lang, dir } of DIRS) {
      test(`63-char contender layout at ${width}px, text ×${scale}, ${dirName} (issue 597)`, async ({ page }) => {
        test.setTimeout(60_000);
        await openLongNames(page, width, scale, lang);
        await expect(page.locator("html")).toHaveAttribute("dir", dir);

        // 1. Contest list row: shortened identity visible, nothing overflows its row or document.
        const row = page.getByTestId(`name-row-${LONG_NAME}`);
        await expect(row.locator(".mg-row-sub")).toContainText("8ZtW…R97P");
        const listIssues = await page.evaluate((label) => {
          const issues: string[] = [];
          const vw = document.documentElement.clientWidth;
          if (document.documentElement.scrollWidth > vw + 1) {
            issues.push(`document overflows: ${document.documentElement.scrollWidth} > ${vw}`);
          }
          const rowEl = document.querySelector<HTMLElement>(`[data-testid="name-row-${label}"]`)!;
          const rr = rowEl.getBoundingClientRect();
          if (rr.left < -1 || rr.right > vw + 1) issues.push(`list row outside viewport [${rr.left.toFixed(1)}, ${rr.right.toFixed(1)}]`);
          for (const sel of [".mg-row-title", ".mg-row-sub", ".mg-row-trailing"]) {
            const el = rowEl.querySelector<HTMLElement>(sel)!;
            const r = el.getBoundingClientRect();
            if (r.left < rr.left - 1 || r.right > rr.right + 1) issues.push(`${sel} overflows list row`);
            if (sel === ".mg-row-sub" && el.scrollWidth > el.clientWidth + 1) {
              issues.push(`list row sub clips: ${el.scrollWidth} > ${el.clientWidth}`);
            }
          }
          return issues;
        }, LONG_NAME);
        expect(listIssues, "list layout issues").toEqual([]);

        // 2. Detail pane sheet: title clear of close, lead/tally/masternodes stay inside rows.
        await row.tap();
        const detail = page.getByTestId("name-detail-sheet");
        await detail.waitFor();
        await settle(page);
        const detailIssues = await page.evaluate(() => {
          const issues: string[] = [];
          const overlap = (a: DOMRect, b: DOMRect) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0.5;
          const within = (child: DOMRect, parent: DOMRect, name: string) => {
            if (child.left < parent.left - 1 || child.right > parent.right + 1) {
              issues.push(`${name} [${child.left.toFixed(1)}, ${child.right.toFixed(1)}] outside [${parent.left.toFixed(1)}, ${parent.right.toFixed(1)}]`);
            }
          };

          const sheet = document.querySelector<HTMLElement>('[data-testid="name-detail-sheet"]')!;
          const sr = sheet.getBoundingClientRect();
          const body = sheet.querySelector<HTMLElement>(".sheet-body")!;
          if (body.scrollWidth > body.clientWidth + 1) issues.push(`detail sheet body overflows: ${body.scrollWidth} > ${body.clientWidth}`);

          const title = sheet.querySelector<HTMLElement>(".sheet-title")!;
          const close = sheet.querySelector<HTMLElement>(".sheet-close")!;
          within(title.getBoundingClientRect(), sr, "detail title");
          if (title.scrollWidth > title.clientWidth + 1) issues.push(`detail title overflows: ${title.scrollWidth} > ${title.clientWidth}`);
          if (overlap(title.getBoundingClientRect(), close.getBoundingClientRect())) issues.push("detail title overlaps close button");

          const lead = sheet.querySelector<HTMLElement>('[data-testid="name-pane-lead"]')!;
          const leadStrong = lead.parentElement!.querySelector<HTMLElement>("strong")!;
          within(lead.getBoundingClientRect(), sr, "detail lead");
          if (lead.scrollWidth > lead.clientWidth + 1) issues.push(`detail lead overflows: ${lead.scrollWidth} > ${lead.clientWidth}`);
          if (overlap(leadStrong.getBoundingClientRect(), lead.getBoundingClientRect())) issues.push("detail lead overlaps Votes label");

          for (const tallyRow of sheet.querySelectorAll<HTMLElement>(".mg-tally-row")) {
            const tr = tallyRow.getBoundingClientRect();
            within(tr, sr, "detail tally row");
            const tt = tallyRow.querySelector<HTMLElement>(".mg-tally-title")!;
            const tv = tallyRow.querySelector<HTMLElement>(".mg-tally-votes")!;
            within(tt.getBoundingClientRect(), tr, "detail tally title");
            within(tv.getBoundingClientRect(), tr, "detail tally votes");
            if (overlap(tt.getBoundingClientRect(), tv.getBoundingClientRect())) issues.push("detail tally title overlaps vote count");
          }

          for (const mnRow of sheet.querySelectorAll<HTMLElement>('[data-testid="name-pane-masternodes"] > li')) {
            const mr = mnRow.getBoundingClientRect();
            within(mr, sr, "detail masternode row");
            for (const child of [...mnRow.children] as HTMLElement[]) {
              within(child.getBoundingClientRect(), mr, "detail masternode cell");
              if (child.scrollWidth > child.clientWidth + 1) issues.push(`detail masternode cell overflows: ${child.scrollWidth} > ${child.clientWidth}`);
            }
          }
          return issues;
        });
        expect(detailIssues, "detail sheet layout issues").toEqual([]);

        // 3. Vote sheet: check before AND after selecting the 63-character contender.
        await detail.getByTestId("name-vote").tap();
        const sheet = page.getByTestId("name-vote-sheet");
        await sheet.waitFor();
        await settle(page);

        const checkVoteSheet = async (phase: string) => {
          const issues = await page.evaluate((phaseName) => {
            const out: string[] = [];
            const vw = document.documentElement.clientWidth;
            const overlap = (a: DOMRect, b: DOMRect) => Math.min(a.right, b.right) - Math.max(a.left, b.left) > 0.5 && Math.min(a.bottom, b.bottom) - Math.max(a.top, b.top) > 0.5;
            const within = (child: DOMRect, parent: DOMRect, name: string) => {
              if (child.left < parent.left - 1 || child.right > parent.right + 1) {
                out.push(`[${phaseName}] ${name} [${child.left.toFixed(1)}, ${child.right.toFixed(1)}] outside [${parent.left.toFixed(1)}, ${parent.right.toFixed(1)}]`);
              }
            };

            const sheetEl = document.querySelector<HTMLElement>('[data-testid="name-vote-sheet"]')!;
            const sr = sheetEl.getBoundingClientRect();
            const body = sheetEl.querySelector<HTMLElement>(".sheet-body")!;
            if (body.scrollWidth > body.clientWidth + 1) out.push(`[${phaseName}] vote sheet body overflows: ${body.scrollWidth} > ${body.clientWidth}`);

            // Title vs close button
            const title = sheetEl.querySelector<HTMLElement>(".sheet-title")!;
            const close = sheetEl.querySelector<HTMLElement>(".sheet-close")!;
            within(title.getBoundingClientRect(), sr, "title");
            if (title.scrollWidth > title.clientWidth + 1) out.push(`[${phaseName}] title overflows: ${title.scrollWidth} > ${title.clientWidth}`);
            if (overlap(title.getBoundingClientRect(), close.getBoundingClientRect())) out.push(`[${phaseName}] title overlaps close button`);

            // Choices stay inside their row
            for (const choice of sheetEl.querySelectorAll<HTMLElement>(".mg-choice")) {
              const cr = choice.getBoundingClientRect();
              within(cr, sr, "choice row");
              const text = choice.querySelector<HTMLElement>(".mg-choice-text")!;
              within(text.getBoundingClientRect(), cr, "choice text");
              if (text.scrollWidth > text.clientWidth + 1) out.push(`[${phaseName}] choice text overflows: ${text.scrollWidth} > ${text.clientWidth}`);
            }

            // Voter rows: masternode label keeps at least one word per line, nothing overlaps or overflows
            for (const node of sheetEl.querySelectorAll<HTMLElement>('[data-testid^="name-vote-node-"]')) {
              const nr = node.getBoundingClientRect();
              within(nr, sr, "voter row");
              const box = node.querySelector<HTMLElement>('input[type="checkbox"]')!;
              const label = node.querySelector<HTMLElement>("label")!;
              const nameEl = node.querySelector<HTMLElement>(".mg-node-name")!;
              const subEl = node.querySelector<HTMLElement>(".mg-node-sub")!;
              const resultEl = node.querySelector<HTMLElement>(".mg-node-result")!;

              for (const [el, labelName] of [[box, "checkbox"], [label, "label"], [nameEl, "name"], [subEl, "sub"], [resultEl, "result"]] as const) {
                within(el.getBoundingClientRect(), nr, `voter ${labelName}`);
                if (el.scrollWidth > el.clientWidth + 1) out.push(`[${phaseName}] voter ${labelName} overflows: ${el.scrollWidth} > ${el.clientWidth}`);
              }
              if (overlap(box.getBoundingClientRect(), label.getBoundingClientRect())) out.push(`[${phaseName}] voter checkbox overlaps label`);
              if (overlap(label.getBoundingClientRect(), resultEl.getBoundingClientRect())) out.push(`[${phaseName}] voter label overlaps current vote`);
              if (overlap(nameEl.getBoundingClientRect(), subEl.getBoundingClientRect())) out.push(`[${phaseName}] voter name overlaps sub`);

              // Every word in the masternode label must stay intact on a single line (at least one word per line).
              const walker = document.createTreeWalker(nameEl, NodeFilter.SHOW_TEXT);
              const range = document.createRange();
              let textNode: Text | null;
              while ((textNode = walker.nextNode() as Text | null)) {
                const text = textNode.textContent ?? "";
                for (const match of text.matchAll(/[^\s\u2066-\u2069]+/g)) {
                  const start = match.index!;
                  const end = start + match[0].length;
                  range.setStart(textNode, start);
                  range.setEnd(textNode, end);
                  const lineTops = new Set([...range.getClientRects()].filter((r) => r.width > 0.5 && r.height > 0.5).map((r) => Math.round(r.top)));
                  if (lineTops.size > 1) {
                    out.push(`[${phaseName}] masternode label word "${match[0]}" broke across ${lineTops.size} lines (width=${nameEl.getBoundingClientRect().width.toFixed(1)}px)`);
                  }
                }
              }
            }

            // Footer: Vote vs Cancel must not overlap, clip, or overflow the sheet/viewport
            const cancel = sheetEl.querySelector<HTMLElement>('[data-testid="name-vote-cancel"]')!;
            const send = sheetEl.querySelector<HTMLElement>('[data-testid="name-vote-send"]')!;
            const cr = cancel.getBoundingClientRect();
            const br = send.getBoundingClientRect();
            within(cr, sr, "Cancel button");
            within(br, sr, "Vote button");
            if (cr.left < -1 || cr.right > vw + 1) out.push(`[${phaseName}] Cancel outside viewport`);
            if (br.left < -1 || br.right > vw + 1) out.push(`[${phaseName}] Vote outside viewport`);
            if (cancel.scrollWidth > cancel.clientWidth + 1) out.push(`[${phaseName}] Cancel clips: ${cancel.scrollWidth} > ${cancel.clientWidth}`);
            if (send.scrollWidth > send.clientWidth + 1) out.push(`[${phaseName}] Vote clips: ${send.scrollWidth} > ${send.clientWidth}`);
            if (overlap(cr, br)) out.push(`[${phaseName}] Vote overlaps Cancel`);

            return out;
          }, phase);
          expect(issues, `vote sheet (${phase}) layout issues`).toEqual([]);
        };

        await checkVoteSheet("initial");

        // Select the 63-character contender and re-check (including Vote button label & already-voted sub).
        await sheet.getByTestId(`name-choice-id:${ID_1}`).tap();
        await expect(page.getByTestId("name-vote-send")).toContainText("8ZtW…R97P");
        await settle(page);
        await checkVoteSheet("selected");
      });
    }
  }
}
