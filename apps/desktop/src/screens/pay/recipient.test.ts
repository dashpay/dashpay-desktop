import { describe, expect, it, vi } from "vitest";
import type { ContactList, ContactSummaryInfo, UserHit } from "../../api/generated/types";
import { bareSolanaAllowed, directRecipient, editRecipient, parseRecipientInput, recipientSuggestions, resolveRecipient, savedMatches, type RecipientApi } from "./recipient";

const ADDRESS = "yNPbcFfabtNmmxKdGwhHomdYfVs6gikbPf";
const hit: UserHit = { identity: "bob", username: "bob", displayName: "Bob Builder", relation: "contact", unverified: true, avatarUrl: null };
const summary: ContactSummaryInfo = { ...hit, contact: hit.identity, alias: "Bobby", hidden: false, since: null, lastActivityAt: null, channel: "ready" };
const uri = { address: ADDRESS, amount: 25_000_001, label: "Rent", message: "June", memo: null };
const api = (): RecipientApi => ({
  routeLink: vi.fn(async () => ({ kind: "pay" as const, uri, username: "bob" })),
  classifyAddress: vi.fn(async () => ({ kind: "core" as const, scriptHash: false })),
  dashpayVerifyScanned: vi.fn(async () => ({ ...hit, code: { kind: "userLink" as const } })),
});

describe("Pay to", () => {
  it("drops an address quote's recipient on edit, including a change back to the same address", () => {
    const address = { kind: "address", route: "core", username: null, ...uri } as const;
    const before = { address, text: ADDRESS, revision: 0 };
    const cleared = editRecipient(before, "");
    const retyped = editRecipient(cleared, ADDRESS);
    expect(cleared.address).toBeNull();
    expect(retyped).toEqual({ address: null, text: ADDRESS, revision: 2 });
  });

  it("classifies a raw address with the same network and retains its spelling", async () => {
    const backend = api();
    const input = parseRecipientInput(` ${ADDRESS} `);
    expect(await resolveRecipient(backend, "wallet", "testnet", input)).toMatchObject({ kind: "address", address: ADDRESS, route: "core", amount: null });
    expect(backend.classifyAddress).toHaveBeenCalledWith("testnet", ADDRESS);
    expect(backend.routeLink).not.toHaveBeenCalled();
  });

  it.each([`dash:${ADDRESS}?amount=0.25000001&label=Rent&message=June`, `pay:${ADDRESS}`, `dashwallet://pay=${ADDRESS}`])("retains the engine's URI fields for %s", async (text) => {
    const backend = api();
    expect(await resolveRecipient(backend, "wallet", "testnet", parseRecipientInput(text))).toMatchObject({ kind: "address", ...uri, username: "bob" });
    expect(backend.routeLink).toHaveBeenCalledWith("testnet", text);
  });

  it("uses the verified identity from a DashPay user link", async () => {
    const backend = api();
    const link = "dashpay://user?id=fixture&username=bob";
    expect(await resolveRecipient(backend, "wallet", "testnet", parseRecipientInput(link))).toMatchObject({ kind: "user", hit });
    expect(backend.dashpayVerifyScanned).toHaveBeenCalledWith("wallet", link);
    expect(backend.classifyAddress).not.toHaveBeenCalled();
  });

  it("keeps the existing wrong-network and invalid-address messages", async () => {
    const backend: RecipientApi = {
      ...api(),
      classifyAddress: vi.fn().mockResolvedValueOnce({ kind: "invalid", problem: { kind: "invalidBase58Prefix" } }).mockResolvedValueOnce({ kind: "invalid", problem: { kind: "notBech32mOrBase58" } }),
    };
    const input = parseRecipientInput(ADDRESS);
    expect(await resolveRecipient(backend, "wallet", "mainnet", input)).toMatchObject({ kind: "invalid", error: "This address is not valid on this network." });
    expect(await resolveRecipient(backend, "wallet", "mainnet", input)).toMatchObject({ kind: "invalid", error: "The recipient address is not valid. Please recheck." });
  });

  it("detects external crypto addresses and payment URIs for Dash DEX handoff", async () => {
    const backend: RecipientApi = {
      ...api(),
      classifyAddress: vi.fn(async () => ({ kind: "invalid" as const, problem: { kind: "notBech32mOrBase58" as const } })),
    };
    const btc = parseRecipientInput("bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4");
    expect(await resolveRecipient(backend, "wallet", "mainnet", btc)).toMatchObject({
      kind: "externalCrypto",
      match: { chain: "BTC", symbol: "BTC", assetId: "BTC.BTC", address: "bc1qw508d6qejxtdg4y5r3zarvary0c5xw7kv8f3t4" },
    });

    const ethUri = parseRecipientInput("ethereum:0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045@42161?value=500000000000000000");
    expect(ethUri.kind).toBe("externalLink");
    expect(await resolveRecipient(backend, "wallet", "mainnet", ethUri)).toMatchObject({
      kind: "externalCrypto",
      match: { chain: "ARB", assetId: "ARB.ETH", address: "0xd8dA6BF26964aF9D7eEd9e03E53415D37aA96045", externalAmount: "0.5" },
    });

    const near = parseRecipientInput("alice.near");
    expect(near.kind).toBe("externalLink");
    expect(await resolveRecipient(backend, "wallet", "mainnet", near)).toMatchObject({
      kind: "externalCrypto",
      match: { chain: "NEAR", assetId: "NEAR.NEAR", address: "alice.near" },
    });
  });

  it("refuses a link or an address with a tag in it, and says why, without asking anyone", async () => {
    const backend = api();
    for (const text of [
      "ripple:rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH?amount=100&dt=104398712",
      "rN7n7otQDd6FczFgLdSqtcsAUxDkw6fzRH?dt=104398712",
      "X7AcgcsBL6XDcUb289X4mJ8djcdyKaGZMhc9YTE92ehJ2Fu",
      "ton://transfer/EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c?text=104398712",
    ]) {
      const input = parseRecipientInput(text);
      expect(directRecipient(input), text).toBe(true);
      expect(await resolveRecipient(backend, "wallet", "mainnet", input), text).toEqual({
        kind: "invalid",
        error: "Swaps can't send a tag or memo. Use an address that needs none.",
      });
    }
    const token = parseRecipientInput("ton://transfer/EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c?jetton=EQAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAM9c&amount=1000000");
    expect(await resolveRecipient(backend, "wallet", "mainnet", token)).toEqual({ kind: "invalid", error: "Swaps can't send the token this link asks for." });
    expect(backend.classifyAddress).not.toHaveBeenCalled();
    expect(backend.routeLink).not.toHaveBeenCalled();
  });

  it("offers a saved contact for a pasted identity ID, not a Solana swap, when the wallet has an identity", async () => {
    const id = "5DbLr6P8yCBAMkdA4ExPTHnRdZyTU3cJZWKyNaVhnYBP";
    const backend: RecipientApi = {
      ...api(),
      classifyAddress: vi.fn(async () => ({ kind: "invalid" as const, problem: { kind: "notBech32mOrBase58" as const } })),
    };
    const input = parseRecipientInput(id);
    expect(input.kind).toBe("address");
    const resolved = await resolveRecipient(backend, "wallet", "mainnet", input, bareSolanaAllowed({ kind: "identity", identity: "me" }));
    expect(resolved).toMatchObject({ kind: "invalid" });
    const contact = { ...summary, contact: id, identity: id };
    const list: ContactList = { updating: false, sections: [{ section: "contacts", contacts: [contact] }] };
    expect(recipientSuggestions(list, undefined)).toMatchObject([{ kind: "contact", payee: { contact: id } }]);
  });

  it.each([{ kind: "starting" }, { kind: "error" }, { kind: "identity", identity: "me" }] as const)("never reads a bare identity-length string as Solana while the owner is %o", (owner) => {
    expect(bareSolanaAllowed(owner)).toBe(false);
  });

  it("still offers Solana for a solana: URI with an identity, and for a bare key without one", async () => {
    const key = "5DbLr6P8yCBAMkdA4ExPTHnRdZyTU3cJZWKyNaVhnYBP";
    const backend: RecipientApi = {
      ...api(),
      classifyAddress: vi.fn(async () => ({ kind: "invalid" as const, problem: { kind: "notBech32mOrBase58" as const } })),
    };
    const sol = { kind: "externalCrypto", match: { chain: "SOL", assetId: "SOL.SOL", address: key } };
    const uri = parseRecipientInput(`solana:${key}?amount=1.5`);
    expect(uri.kind).toBe("externalLink");
    expect(await resolveRecipient(backend, "wallet", "mainnet", uri, bareSolanaAllowed({ kind: "identity", identity: "me" }))).toMatchObject({ ...sol, match: { ...sol.match, externalAmount: "1.5" } });
    expect(await resolveRecipient(backend, "wallet", "mainnet", parseRecipientInput(key), bareSolanaAllowed({ kind: "join", reason: null }))).toMatchObject(sol);
  });

  it("lists matching contacts before other network usernames and keeps the contact's alias", () => {
    const list: ContactList = { updating: false, sections: [{ section: "contacts", contacts: [summary] }] };
    const network = { ...hit, identity: "other", username: "bobby", relation: "stranger" as const };
    expect(recipientSuggestions(list, [network, hit])).toMatchObject([
      { kind: "contact", payee: { contact: hit.identity, name: "Bobby" } },
      { kind: "user", hit: network },
    ]);
  });
});

describe("Pay to, a saved address's label", () => {
  const entry = (label: string, address: string, purpose: "send" | "receive" = "send") => ({ address, label, purpose, createdAt: null });
  const BOOK = [entry("Alice", "yAlice"), entry("alice's shop", "yShop"), entry("Bob", "yBob"), entry("Alice (mine)", "yMine", "receive"), entry("", "yNone")];

  it("finds the sending entries whose label holds the typed name, ignoring case, best match first", () => {
    expect(savedMatches(BOOK, "alice").map((e) => e.address)).toEqual(["yAlice", "yShop"]);
    expect(savedMatches(BOOK, " SHOP ").map((e) => e.address)).toEqual(["yShop"]);
  });

  it("finds nothing for an empty name, no match, or a receiving address", () => {
    expect(savedMatches(BOOK, "")).toEqual([]);
    expect(savedMatches(BOOK, "carol")).toEqual([]);
    expect(savedMatches(BOOK, "mine")).toEqual([]);
  });

  it("offers at most three", () => {
    const many = ["a1", "a2", "a3", "a4"].map((l) => entry(l, `y${l}`));
    expect(savedMatches(many, "a")).toHaveLength(3);
  });
});
