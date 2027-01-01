// Who a payment to a contact pays, as its review names them (DP3-06 D26). A username is a name for the
// contact only while it is theirs: it is looked up once the payee is picked, and the review writes
// `@username` only when Platform says it still belongs to them. Until then, and whenever it does not
// say so, the review shows the short identity id in the same place. Nothing waits for the answer.

import { useState, type ReactNode } from "react";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useBackend } from "../../api/queries";
import { usePlatformReach } from "../../api/syncItems";
import { type Named } from "../../contacts/model";
import { marked, useAskedAgain } from "../../contacts/searchWait";
import { payeeOf, type Payee } from "./contact";

/** An answer older than this is asked for again when a review opens. */
const FRESH_MS = 5 * 60_000;

/** Whether `who`'s username is still theirs: `null` until Platform answers, and when it did not. Asked before the app was
 * ready, or offline, it is asked again by itself.
 * `recheck`, as a review opens: asks again after a failure or an old answer. */
export function useNameStillTheirs(walletId: string, who: Named | null): { theirs: boolean | null; recheck: () => void } {
  const b = useBackend();
  const client = useQueryClient();
  const username = who?.username?.trim() || null;
  const { reach, now } = usePlatformReach(walletId);
  const queryKey = ["payeeName", walletId, who?.contact, username] as const;
  const answer = useQuery({
    queryKey,
    queryFn: () => marked(async () => (await b.resolveUser(walletId, username!))?.identity === who!.contact, now),
    enabled: username !== null,
    retry: false,
    staleTime: Infinity,
    gcTime: 0,
  });
  useAskedAgain(answer.isError && !answer.isFetching ? answer.error : null, reach, () => answer.refetch({ cancelRefetch: false }));
  return {
    theirs: answer.isError ? null : (answer.data ?? null),
    recheck: () => {
      if (answer.isError || (answer.data !== undefined && Date.now() - answer.dataUpdatedAt > FRESH_MS)) void client.resetQueries({ queryKey, exact: true });
    },
  };
}

/** The payee a review shows, and how it would show them the other way (by username, or by id): the
 * room both take is held from the review's first frame. `other` is `null` when there is one way. */
export interface ReviewedPayee {
  payee: Payee;
  other: Payee | null;
  /** `payee` is written by username. */
  named: boolean;
}

/** `who` as the review that is `open` names them: by the username they had when it opened, while
 * `theirs` says it is still theirs, else by id. A username that comes later waits for the next
 * review, as it has no room in this one. */
export function useReviewedPayee(who: Named, theirs: boolean, open: boolean): ReviewedPayee {
  const username = who.username?.trim() || null;
  const [asked, setAsked] = useState<{ open: boolean; username: string | null }>({ open: false, username: null });
  if (open !== asked.open) setAsked({ open, username: open ? username : asked.username });
  return reviewedPayee(who, asked.username, theirs);
}

export function reviewedPayee(who: Named, asked: string | null, theirs: boolean): ReviewedPayee {
  const named = theirs && asked !== null && asked === (who.username?.trim() || null);
  const by = (username: string | null) => payeeOf({ ...who, username });
  return { payee: by(named ? asked : null), other: asked === null ? null : by(named ? null : asked), named };
}

/** What a payment being authorized says of its payee: what the review said at the press, although
 * the username is confirmed meanwhile, so the confirmation does not take the PIN step away. Any other
 * change is said at once. */
export function useSaidPayee(now: ReviewedPayee, authorizing: boolean): Payee {
  const [said, setSaid] = useState(now.payee);
  const says = saidPayee(said, now, authorizing);
  if (says !== said) setSaid(says);
  return says;
}

export function saidPayee(said: Payee, now: ReviewedPayee, authorizing: boolean): Payee {
  return (authorizing ? reviewStands(said, now) : samePayee(said, now.payee)) ? said : now.payee;
}

/** Whether a review that said `said` still says as much: its words are the same, or only confirm the
 * username it was waiting for. */
export const reviewStands = (said: Payee, now: ReviewedPayee): boolean => samePayee(said, now.payee) || (now.named && samePayee(said, now.other));

const samePayee = (a: Payee, b: Payee | null): boolean => b !== null && a.name === b.name && a.sub === b.sub;

/** Words that may change while they are read, in the room of the longer of them and `other`. */
export function KeepsRoom({ other, children }: { other: string | null; children: ReactNode }) {
  return (
    <span className="keeps-room" data-room={other ?? undefined}>
      <span>{children}</span>
    </span>
  );
}
