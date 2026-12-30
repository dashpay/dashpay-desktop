/** The logo of the merchant a payment bought a gift card from. */
export function GiftLogo({ logo, size }: { logo: string; size: number }) {
  return <img className="tx-gift-logo" src={logo} alt="" width={size} height={size} />;
}
