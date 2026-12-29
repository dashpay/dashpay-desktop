import { useQuery } from "@tanstack/react-query";
import type { PurchaseIntent } from "../../api/generated/types";
import { keys, PENDING_MOVE_REFETCH_MS, useBackend } from "../../api/queries";
import { useT } from "../../i18n";

/** Where the Dash moved from Shielded for an order that can't be paid any more is; nothing when none was. */
export function MovedNote({ walletId, provider, order }: { walletId: string } & Pick<PurchaseIntent, "provider" | "order">) {
  const t = useT();
  const b = useBackend();
  const moves = useQuery({
    queryKey: [...keys.balance(walletId), "purchase", provider, order],
    queryFn: () => b.purchaseMoves(walletId, provider, order),
    refetchInterval: (q) => (q.state.data?.some((m) => m.arriving) ? PENDING_MOVE_REFETCH_MS : false),
    retry: false,
  }).data;
  if (!moves?.length) return null;
  return (
    <p className="field-hint" data-testid="gift-moved-note">
      {t(moves.some((m) => m.arriving) ? "giftCards.funding.coming" : "giftCards.funding.arrived")}
    </p>
  );
}
