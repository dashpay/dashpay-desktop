import { tipName, type TipRecipient } from "../../dashpay/tips";
import { useT } from "../../i18n";

/** What a payment review says of a username it pays at a public address, under their name (`inRow`) or under the review's
 * list; nothing for one paid in Shielded. */
export function PublicRecipient({ tip, inRow = false }: { tip: TipRecipient | undefined; inRow?: boolean }) {
  const t = useT();
  if (!tip || tip.kind === "shielded") return null;
  const Line = inRow ? "span" : "p";
  return (
    <Line className={inRow ? "confirm-fiat" : "sheet-text"} data-testid="review-public-recipient">
      {t.rich(`dashpay.tips.receives.${tip.kind}`, { name: <span className="verbatim">{tipName(tip)}</span> })}
    </Line>
  );
}
