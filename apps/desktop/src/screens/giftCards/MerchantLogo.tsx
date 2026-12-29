import { useQuery } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useBackend } from "../../api/queries";
import { monogramTone } from "../../explore/model";
import { merchantInitials, type UnifiedMerchant } from "./model";

const PNG_DATA_URL = /^data:image\/png;base64,[A-Za-z0-9+/]+={0,2}$/;

export function MerchantLogo({
  walletId,
  networkDir,
  merchant,
  piggySignedIn,
  piggyCatalogReady,
  large = false,
}: {
  walletId: string;
  networkDir: string;
  merchant: UnifiedMerchant;
  piggySignedIn: boolean;
  piggyCatalogReady: boolean;
  large?: boolean;
}) {
  const b = useBackend();
  const ref = useRef<HTMLSpanElement>(null);
  const [seen, setSeen] = useState(large || typeof IntersectionObserver === "undefined");
  useEffect(() => {
    const node = ref.current;
    if (seen || !node) return;
    const observer = new IntersectionObserver(
      (entries) => {
        if (entries.some((e) => e.isIntersecting)) setSeen(true);
      },
      { rootMargin: "120px" },
    );
    observer.observe(node);
    return () => observer.disconnect();
  }, [seen]);

  const ctxId = merchant.ctx?.hasLogo ? merchant.ctx.id : null;
  const piggyBrandId = merchant.piggy && piggySignedIn ? merchant.piggy.brand.id : null;
  const bitrefillId = merchant.bitrefill ? merchant.bitrefill.id : null;
  const cardsrelayId = merchant.cardsrelayOffers.find((o) => o.hasLogo)?.id ?? null;

  const ctxLogo = useQuery({
    queryKey: ["ctxGiftCards", networkDir, "logo", ctxId],
    queryFn: () => b.ctxGiftCardLogo(ctxId!),
    enabled: seen && ctxId !== null,
    staleTime: Infinity,
    gcTime: 30 * 60_000,
    retry: false,
  });

  const ctxDone = ctxId === null || (!ctxLogo.isPending && !ctxLogo.data);

  const piggyLogo = useQuery({
    queryKey: ["giftCards", walletId, "logo", piggyBrandId],
    queryFn: () => b.giftCardLogo(walletId, piggyBrandId!),
    enabled: seen && piggyBrandId !== null && piggyCatalogReady && ctxDone,
    staleTime: Infinity,
    gcTime: 30 * 60_000,
    retry: false,
  });

  const piggyDone = piggyBrandId === null || !piggyCatalogReady || (!piggyLogo.isPending && !piggyLogo.data);

  const bitrefillLogo = useQuery({
    queryKey: ["bitrefillGiftCards", networkDir, "logo", bitrefillId],
    queryFn: () => b.bitrefillGiftCardLogo(bitrefillId!),
    enabled: seen && bitrefillId !== null && ctxDone && piggyDone,
    staleTime: Infinity,
    gcTime: 30 * 60_000,
    retry: false,
  });

  const bitrefillDone = bitrefillId === null || (!bitrefillLogo.isPending && !bitrefillLogo.data);

  const cardsrelayLogo = useQuery({
    queryKey: ["cardsrelayGiftCards", networkDir, "logo", cardsrelayId],
    queryFn: () => b.cardsrelayGiftCardLogo(cardsrelayId!),
    enabled: seen && cardsrelayId !== null && ctxDone && piggyDone && bitrefillDone,
    staleTime: Infinity,
    gcTime: 30 * 60_000,
    retry: false,
  });

  const raw = ctxLogo.data ?? piggyLogo.data ?? bitrefillLogo.data ?? cardsrelayLogo.data ?? null;
  const src = raw && PNG_DATA_URL.test(raw) ? raw : null;
  const size = large ? 38 : 32;

  return (
    <span
      ref={ref}
      className={`gift-logo-tile${large ? " is-large" : ""}${src ? " has-image" : ` is-fallback tone-${monogramTone(merchant.name)}`}`}
      aria-hidden="true"
    >
      {src ? <img src={src} alt="" width={size} height={size} /> : merchantInitials(merchant.name)}
    </span>
  );
}
