type Recorded = { result: unknown };
type Snapshot = { calls: Recorded[]; pending?: { calls: Recorded[] } };

/** `expected.json`'s text: indented, but each element of an array a call answered on one line. */
export function snapshotText(expected: Snapshot): string {
  const lines: string[] = [];
  const short = (calls: Recorded[]) =>
    calls.map((c) => (Array.isArray(c.result) ? { ...c, result: c.result.map((e) => `\u0000${lines.push(JSON.stringify(e)) - 1}`) } : c));
  const { calls, pending } = expected;
  const shown = { ...expected, ...(pending ? { pending: { ...pending, calls: short(pending.calls) } } : {}), calls: short(calls) };
  return `${JSON.stringify(shown, null, 2).replace(/"\\u0000(\d+)"/g, (_, n: string) => lines[Number(n)]!)}\n`;
}
