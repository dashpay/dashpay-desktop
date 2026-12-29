import type { ReactNode } from "react";
import type { NetworkInfo } from "../../api/generated/types";
import { AddressLine } from "../../components/AddressLine";
import { DashButton } from "../../components/basics";
import { DetailRow } from "../../components/detail";
import { useUi } from "../../app/ui";
import { useDisplay } from "../../format/display";
import { detailDate } from "../../format/tx";
import { formatLocale, useT } from "../../i18n";
import type { ShieldedFlow } from "../../shielded/flow";

/** Before a payment is finished whose recipient was paid again since, or may have been: both payments, and that
 * finishing the first can pay them twice. One to an address alone says which; one to a username that may receive somewhere
 * else now says the address it still goes to. */
export function FinishReview({ flow, network }: { flow: ShieldedFlow; network: NetworkInfo }) {
  const t = useT();
  const shown = useDisplay(network);
  const discreet = useUi((s) => s.discreet);
  const request = flow.request?.kind === "resume" ? flow.request : null;
  if (!request?.review) return null;
  const { duffs, since, receives, changed } = request.review;
  const { madeAt, count, last, unnamed } = since ?? { madeAt: null, count: 0, last: null, unnamed: false };
  const name = request.recipientName ? <bdi className="verbatim" dir="ltr">{request.recipientName}</bdi> : null;
  const missing = name ? t.rich("pay.finish.unnamedUser", { name }) : t("pay.finish.unnamed");
  const lead = (): ReactNode => {
    if (count === 0) return missing;
    if (count === 1) return name ? t.rich("pay.finish.again", { name }) : t("pay.finish.againAddress");
    return name ? t.rich("pay.finish.several", { count, name }) : t("pay.finish.severalAddress", { count });
  };
  // Two amounts that would read alike and are not are both said whole.
  const alike = duffs !== null && last?.duffs != null && last.duffs !== duffs && shown.brief(last.duffs) === shown.brief(duffs);
  const amount = (d: number) => (discreet ? shown.masked() : alike ? shown.withUnit(d) : shown.briefWithUnit(d));
  const row = (d: number | null, at: number | null): ReactNode => {
    const what = d === null ? null : <bdi dir="ltr">{amount(d)}</bdi>;
    if (at === null) return what;
    const when = <span className="finish-when">{detailDate(new Date(at * 1000), formatLocale(undefined))}</span>;
    return what ? t.rich("pay.finish.amountWhen", { amount: what, when }) : when;
  };
  return (
    <>
      {changed && (
        <p className="form-problem" role="alert" data-testid="finish-changed">
          {t("pay.finish.changed")}
        </p>
      )}
      {receives && request.recipient && (
        <p className="sheet-text" data-testid="finish-receives">
          {t.rich(`pay.finish.receives.${receives}`, { name })}
        </p>
      )}
      {(receives || !name) && request.recipient && (
        <p className="sheet-text finish-address">
          <AddressLine address={request.recipient} testId="finish-address" mono whole />
        </p>
      )}
      {since && (
        <p className="sheet-text" data-testid="finish-lead">
          {lead()}
        </p>
      )}
      {count > 0 && unnamed && (
        <p className="sheet-text" data-testid="finish-unnamed">
          {missing}
        </p>
      )}
      <dl className="detail-list">
        {(since || duffs !== null) && (
          <DetailRow label={t("pay.finish.row.first")} testId="finish-first">
            {row(duffs, madeAt)}
          </DetailRow>
        )}
        {last && (
          <DetailRow label={t(count > 1 ? "pay.finish.row.last" : "pay.finish.row.again")} testId="finish-last">
            {row(last.duffs, last.at)}
          </DetailRow>
        )}
      </dl>
      <div className="sheet-actions">
        <DashButton variant="tintedGray" size="large" data-autofocus="top" data-testid="finish-back" onClick={() => flow.decideFinish(false)}>
          {t("transfer.shielded.unrecorded.back")}
        </DashButton>
        <DashButton variant="filledBlue" size="large" arm data-testid="finish-go" onClick={() => flow.decideFinish(true)}>
          {t("pay.earlier.finishGo")}
        </DashButton>
      </div>
    </>
  );
}
