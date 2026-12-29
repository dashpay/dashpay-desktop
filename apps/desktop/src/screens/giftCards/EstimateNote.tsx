/** Under an order's price: why it can't be paid, or that its payment is being prepared. `cleared`: what stood here until
 * the app read it again itself; its room stays, so the button under it does not move. */
export function EstimateNote({ issue, cleared, preparing }: { issue: string | null; cleared: string | null; preparing: string | null }) {
  if (issue) return <p className="form-problem" role="alert" data-testid="gift-estimate-issue">{issue}</p>;
  if (cleared) return <p className="form-problem gift-note-cleared" aria-hidden="true">{cleared}</p>;
  return preparing && <p className="field-hint" role="status">{preparing}</p>;
}
