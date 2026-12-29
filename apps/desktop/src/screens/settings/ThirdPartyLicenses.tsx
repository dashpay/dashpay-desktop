// Settings ▸ About ▸ Third-party licenses: the notice every bundle ships
// (licenses/THIRD-PARTY-LICENSES.txt, scripts/licenses.mjs). The text is a chunk of its own, loaded
// when the sheet opens.

import { useEffect, useState } from "react";
import { Sheet } from "../../components/sheet";
import { useT } from "../../i18n";

export interface NoticeBlock {
  title: string | null;
  text: string;
}

/** The notice's blocks, as its rules (lines of 78 `=`, 78 `-` under a license's title) part them. */
export function noticeBlocks(notice: string): NoticeBlock[] {
  return notice
    .split(/^={78}\n/m)
    .map((block) => block.trim())
    .filter(Boolean)
    .map((block) => {
      const [head, title] = /^(License of: [^]*?)\n-{78}\n+/.exec(block) ?? [];
      if (head) return { title: title.replace(/\n\s*/g, " "), text: block.slice(head.length) };
      return /^(?:PART \d|\d+\.)[^\n]*$/.test(block) ? { title: block, text: "" } : { title: null, text: block };
    });
}

export const loadNotice = () => import("../../../licenses/THIRD-PARTY-LICENSES.txt?raw").then((module) => module.default);

/** The blocks; each is laid out only near the viewport, at a height guessed from its lines until then. */
export function NoticeText({ blocks, label }: { blocks: NoticeBlock[]; label: string }) {
  return (
    <div className="notice-text" role="document" aria-label={label} tabIndex={0} lang="en" dir="ltr" data-testid="third-party-licenses-text">
      {blocks.map(({ title, text }, i) => (
        <section key={i} style={{ containIntrinsicBlockSize: `auto calc(${text.split("\n").length + 2} * var(--dw-type-footnote-line))` }}>
          {title && <h3>{title}</h3>}
          {text && <pre>{text}</pre>}
        </section>
      ))}
    </div>
  );
}

export function ThirdPartyLicensesSheet({ onClose }: { onClose: () => void }) {
  const t = useT();
  const title = t("settings.about.license.thirdPartyOpen");
  const [blocks, setBlocks] = useState<NoticeBlock[] | "failed" | null>(null);
  useEffect(() => {
    let open = true;
    loadNotice().then(
      (notice) => open && setBlocks(noticeBlocks(notice)),
      () => open && setBlocks("failed"),
    );
    return () => {
      open = false;
    };
  }, []);
  return (
    <Sheet title={title} width="large" testId="third-party-licenses" onClose={onClose}>
      {blocks === "failed" ? (
        <p className="form-problem" role="alert">
          {t("onboarding.error.generic")}
        </p>
      ) : blocks ? (
        <NoticeText blocks={blocks} label={title} />
      ) : (
        <div className="notice-text" role="status" aria-busy="true" aria-label={t("common.loading")} />
      )}
    </Sheet>
  );
}
