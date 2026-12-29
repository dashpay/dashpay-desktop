/** Tests: waits until the clock shows a later millisecond. A read counts as taken after a spend only then, and a
 * 2 ms timer may end within the millisecond it was set in: Node counts it from the start of the event loop's turn. */
export async function nextMillisecond() {
  const at = Date.now();
  while (Date.now() <= at) await new Promise((r) => setTimeout(r, 1));
}
