// A clock for waits shown on screen: milliseconds that a change of the date or time zone never
// moves (`performance.now()`). It may stop while the phone sleeps, so a wait read from dw-app is
// read again on return and after every refusal; counted here it can only run long, never short.

export function monotonicMs(): number {
  return performance.now();
}
