// Asked once, before Swap or gift cards first reach an outside service: which ones, and what they
// see. Continue agrees; closing it sends nothing (services/agreed.ts).

import type { ReactNode } from "react";
import { DashButton } from "../../components/basics";
import { VectorIcon, type VectorName } from "../../components/icons/vector";
import { Sheet } from "../../components/sheet";
import { useT } from "../../i18n";
import { listed } from "../../network/choice";
import type { ProviderId } from "../giftCards/model";
import { openGiftCardSettings } from "../giftCards/sellers";
import { useProviderName } from "../giftCards/ProviderIdentity";
import { agreeToServices } from "../../services/agreed";
import "./services.css";

type Point = { icon: VectorName; title: string; text: string };

function ServicesSheet({ title, names, points, testId, onContinue, onClose, children }: { title: string; names: string[]; points: Point[]; testId: string; onContinue: () => void; onClose: () => void; children?: ReactNode }) {
  const t = useT();
  return (
    <Sheet title={title} width="small" testId={testId} onClose={onClose}>
      <p className="services-names" data-testid="services-names">
        {listed(names)}
      </p>
      <ul className="services-points" role="list">
        {points.map((p) => (
          <li key={p.title}>
            <span className="services-icon" aria-hidden="true">
              <VectorIcon name={p.icon} size={22} />
            </span>
            <span className="services-point">
              <strong>{p.title}</strong>
              <span>{p.text}</span>
            </span>
          </li>
        ))}
      </ul>
      <div className="services-actions">
        <DashButton variant="filledBlue" size="large" fill data-autofocus data-testid="services-continue" onClick={onContinue}>
          {t("services.continue")}
        </DashButton>
        {children}
      </div>
    </Sheet>
  );
}

export function SwapServicesSheet({ onAgreed, onClose }: { onAgreed: () => void; onClose: () => void }) {
  const t = useT();
  return (
    <ServicesSheet
      title={t("services.swap.title")}
      names={[t("dex.route.near"), t("dex.route.maya")]}
      points={[
        { icon: "swap", title: t("services.swap.detailsTitle"), text: t("services.swap.details") },
        { icon: "globe", title: t("services.swap.ipTitle"), text: t("services.swap.ip") },
        { icon: "eye", title: t("services.swap.publicTitle"), text: t("services.swap.public") },
      ]}
      testId="swap-services"
      onContinue={() => {
        agreeToServices(["swap"]);
        onAgreed();
      }}
      onClose={onClose}
    />
  );
}

function ipText(sellers: readonly ProviderId[]) {
  if (!sellers.includes("cardsrelay")) return sellers.includes("bitrefill") ? "services.giftCards.ipBitrefill" : "services.giftCards.ip";
  return sellers.includes("bitrefill") ? "services.giftCards.ipBitrefillCardsRelay" : "services.giftCards.ipCardsRelay";
}

export function GiftServicesSheet({ sellers, onAgreed, onClose }: { sellers: readonly ProviderId[]; onAgreed: () => void; onClose: () => void }) {
  const t = useT();
  const name = useProviderName();
  return (
    <ServicesSheet
      title={t("services.giftCards.title")}
      names={sellers.map(name)}
      points={[
        { icon: "mail", title: t("services.giftCards.emailTitle"), text: t("services.giftCards.email") },
        { icon: "giftCard", title: t("services.giftCards.orderTitle"), text: t("services.giftCards.order") },
        { icon: "globe", title: t("services.giftCards.ipTitle"), text: t(ipText(sellers)) },
      ]}
      testId="gift-services"
      onContinue={() => {
        agreeToServices(sellers);
        onAgreed();
      }}
      onClose={onClose}
    >
      <DashButton variant="tintedGray" size="large" fill data-testid="services-choose" onClick={openGiftCardSettings}>
        {t("services.giftCards.choose")}
      </DashButton>
    </ServicesSheet>
  );
}
