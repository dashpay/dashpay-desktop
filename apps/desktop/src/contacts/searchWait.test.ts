import { QueryClient, QueryObserver } from "@tanstack/react-query";
import { describe, expect, it, vi } from "vitest";
import { due, marked, markedAs, markOf, type Reach } from "./searchWait";

const refusal = (code: string) => ({ code, message: code, data: null });
const EARLY = "platform.context_unavailable";

/** The mark of a search refused with `code`, where the network was `began`, then `ended`. */
async function refused(code: string, began: Reach, ended: Reach = began) {
  let reach = began;
  const error = refusal(code);
  await expect(marked(async () => { reach = ended; throw error; }, () => reach)).rejects.toBe(error);
  return markOf(error)!;
}

describe("a username search refused before the app is ready", () => {
  it.each([EARLY, "platform.unavailable", "platform.timeout"])("goes on after %s, and is asked again once the app is ready", async (code) => {
    const mark = await refused(code, "none");
    expect(mark.early).toBe(true);
    expect([due(mark, "none"), due(mark, "ready"), due(mark, "live")]).toEqual([false, true, false]);
  });

  it("counts where the app got ready, or stopped being so, while it ran", async () => {
    expect((await refused(EARLY, "none", "live")).early).toBe(true);
    expect((await refused(EARLY, "live", "none")).early).toBe(true);
  });

  it("is a failure where the refusal is an answer, or the app was ready", async () => {
    expect((await refused("invalid_argument", "none")).early).toBe(false);
    expect((await refused(EARLY, "live")).early).toBe(false);
    expect((await refused(EARLY, "ready")).early).toBe(false);
  });

  it("marks an answer that stands for the failure as the failure is, each on its own", async () => {
    const error = refusal(EARLY);
    await marked(async () => { throw error; }, () => "none").catch(() => undefined);
    const shown = markedAs({ kind: "unknown" }, error);
    expect(markOf(shown)).toBe(markOf(error));
    expect(markOf({ kind: "unknown" })).toBeNull();
    expect(markOf(markedAs({ kind: "unknown" }, new Error("not asked through it")))).toBeNull();
  });

  it("marks an answer that says it couldn't be read, as a failure", async () => {
    const unread = (a: { kind: string }) => a.kind === "unknown";
    const early = await marked(async () => ({ kind: "unknown" }), () => "none", unread);
    expect(markOf(early)).toEqual({ early: true, away: true, asked: false });
    let reach: Reach = "live";
    const away = await marked(async () => { reach = "ready"; return { kind: "unknown" }; }, () => reach, unread);
    expect(markOf(away)).toEqual({ early: false, away: true, asked: false });
    expect(markOf(await marked(async () => ({ kind: "available" }), () => "none", unread))).toBeNull();
  });

  it("marks nothing on an answer", async () => {
    await expect(marked(async () => "found", () => "none")).resolves.toBe("found");
    expect(markOf(null)).toBeNull();
    expect(markOf(refusal(EARLY))).toBeNull();
  });
});

describe("a username search that failed", () => {
  it("is not asked again by itself while nothing changes", async () => {
    const mark = await refused("platform.unavailable", "live");
    expect([due(mark, "live"), due(mark, "live")]).toEqual([false, false]);
  });

  it.each(["none", "ready"] as const)("is asked again once when the peers are back after %s", async (away) => {
    const mark = await refused("platform.unavailable", "live");
    expect([due(mark, away), due(mark, "live"), due(mark, away), due(mark, "live")]).toEqual([false, true, false, false]);
  });

  it("is asked again where the peers came while it ran", async () => {
    expect(due(await refused("platform.unavailable", "ready", "live"), "live")).toBe(true);
  });
});

it("two screens that show one search ask it again once, also where the one that asked is gone", async () => {
  let reach: Reach = "none";
  const search = vi.fn(async (): Promise<string[]> => { if (reach === "none") throw refusal(EARLY); return ["found"]; });
  const client = new QueryClient();
  const options = { queryKey: ["search"], queryFn: () => marked(search, () => reach), retry: false };
  const [asker, other, third] = [0, 1, 2].map(() => new QueryObserver(client, options));
  const leave = asker.subscribe(() => undefined);
  other.subscribe(() => undefined);
  third.subscribe(() => undefined);
  await vi.waitFor(() => expect(other.getCurrentResult().isError).toBe(true));
  leave();
  reach = "live";
  for (const screen of [other, third]) {
    const { isFetching, error, refetch } = screen.getCurrentResult();
    const mark = isFetching ? null : markOf(error);
    if (mark && due(mark, reach)) void refetch({ cancelRefetch: false });
  }
  await vi.waitFor(() => expect(other.getCurrentResult().data).toEqual(["found"]));
  expect(third.getCurrentResult().data).toEqual(["found"]);
  expect(search).toHaveBeenCalledTimes(2);
  client.clear();
});
