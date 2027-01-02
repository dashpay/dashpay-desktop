/** While `panel` slides in, or back after a drag, its PIN and amount keys and the balances to pay from take no tap (pin.css,
 * `data-arriving`): one would be under a finger aimed at where another comes to rest, and dots don't show a wrong digit. It ends once two looks in a
 * row, a frame apart, find the sheet in its place, however long that takes, or nothing that moves it any more (reduced
 * motion, a slide cut short), so the keys are never left dead. Returns what ends it at once. */
export function holdPinKeys(panel: HTMLElement): () => void {
  const moving = () => panel.getAnimations().some((a) => a.playState === "running");
  if (!moving()) return () => undefined;
  const view = panel.ownerDocument.defaultView!;
  const inPlace = () => {
    const at = getComputedStyle(panel).transform;
    return at === "none" || Math.abs(new DOMMatrixReadOnly(at).m42) < 0.5;
  };
  const twice = () => {
    let still = 0;
    return () => (still = moving() && !inPlace() ? 0 : still + 1) > 1;
  };
  panel.dataset.arriving = "";
  let frame = 0;
  const end = () => {
    view.cancelAnimationFrame(frame);
    view.clearInterval(timer);
    delete panel.dataset.arriving;
  };
  const drawn = twice();
  const look = () => {
    if (drawn()) return end();
    frame = view.requestAnimationFrame(look);
  };
  // A hidden page draws no frame.
  const timed = twice();
  const timer = view.setInterval(() => timed() && end(), 100);
  frame = view.requestAnimationFrame(look);
  return end;
}
