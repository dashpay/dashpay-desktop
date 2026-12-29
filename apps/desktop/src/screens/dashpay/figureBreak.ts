// Where a token's balance breaks onto a second line on a phone when it is wider than its row.

/** The break that keeps both lines within `room`, in this order: after the latest thousands separator
 * that leaves two groups or more on the first line; after the decimal point; after any thousands
 * separator. `null` when the figure fits whole, or when no such break exists (the figure then wraps
 * wherever it must). */
export function figureBreak(text: string, room: number, width: (text: string) => number, sep: { group: string; decimal: string }): number | null {
  if (width(text) <= room) return null;
  const fits = (at: number) => width(text.slice(0, at)) <= room && width(text.slice(at)) <= room;
  const point = text.indexOf(sep.decimal);
  const whole = point < 0 ? text.length : point;
  const groups: number[] = [];
  for (let at = text.lastIndexOf(sep.group, whole - 1); at > 0; at = text.lastIndexOf(sep.group, at - 1)) groups.push(at + sep.group.length);
  const lone = (at: number) => !text.slice(0, at - sep.group.length).includes(sep.group);
  const pointBreak = point >= 0 ? point + sep.decimal.length : null;
  return groups.find((at) => !lone(at) && fits(at)) ?? (pointBreak !== null && fits(pointBreak) ? pointBreak : null) ?? groups.find(fits) ?? null;
}
