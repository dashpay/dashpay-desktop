// dw-fixture-module: never in a production build (vite.config.ts, noFixtureModules).
import type { AppError, WalletConnectProposal, WalletConnectSession, WalletConnectVerifyStatus } from "../api/generated/types";
import {
  BIP122_MAINNET_CHAIN,
  BIP122_TESTNET_CHAIN,
  DASHEVO_MAINNET_CHAIN,
  DASHEVO_TESTNET_CHAIN,
  METHOD_APP_CONNECT,
  METHOD_GET_IDENTITIES,
  isPlausiblePairingUri,
  walletConnectNetworkSupported,
} from "../walletconnect/model";
import type { Handlers } from "./handlers";
import type { World } from "./scenarios";

const fail = (message: string): AppError => ({ code: "invalid_argument", message, data: null });

export interface WalletConnectWorld {
  configured?: boolean;
  persistenceBlocked?: boolean;
  saveFailed?: boolean;
  verifyStatus?: WalletConnectVerifyStatus;
  proposals?: WalletConnectProposal[];
  sessions?: WalletConnectSession[];
}

interface InternalState {
  nextId: number;
  nextHandle: number;
  persistenceBlocked: boolean;
  saveFailed: boolean;
  proposals: WalletConnectProposal[];
  sessions: WalletConnectSession[];
}

const states = new WeakMap<World, InternalState>();

function stateOf(world: World): InternalState {
  let st = states.get(world);
  if (!st) {
    st = {
      nextId: 1001,
      nextHandle: 5001,
      persistenceBlocked: world.walletConnect?.persistenceBlocked ?? false,
      saveFailed: world.walletConnect?.saveFailed ?? false,
      proposals: [...(world.walletConnect?.proposals ?? [])],
      sessions: [...(world.walletConnect?.sessions ?? [])],
    };
    states.set(world, st);
  }
  return st;
}

function configured(world: World): boolean {
  return world.walletConnect?.configured ?? true;
}

function active(world: World): InternalState {
  if (!walletConnectNetworkSupported(world.launch.network.kind)) {
    throw fail("Fixture WalletConnect requires mainnet or testnet.");
  }
  if (!world.settings.ui.walletConnectNetworks.includes(world.launch.network.dirName)) {
    throw fail("Fixture WalletConnect requires experimental toggle enabled.");
  }
  if (world.lock.state !== "unlocked" && world.lock.state !== "unencrypted") {
    throw fail("Fixture WalletConnect requires an unlocked wallet.");
  }
  if (!configured(world)) {
    throw fail("Fixture WalletConnect project ID is unset.");
  }
  return stateOf(world);
}

/** The dapp withdraws every pending proposal and a different dapp proposes, as a relay delivery would. */
export function replaceWalletConnectProposals(world: World): void {
  const st = stateOf(world);
  st.proposals = [
    {
      handle: String(st.nextHandle++),
      id: String(st.nextId++),
      pairingTopic: "fe".repeat(32),
      name: "Other Fixture Dapp",
      description: "A different dapp that proposed after the first one went away.",
      url: "https://other-dapp.fixture.invalid",
      icon: null,
      verifyStatus: "unverified",
      chains: [DASHEVO_TESTNET_CHAIN],
      methods: [METHOD_GET_IDENTITIES],
      expiresAt: Math.floor(Date.now() / 1000) + 300,
    },
  ];
}

export function walletConnectHandlers(): Handlers {
  return {
    walletconnect_status: (_, { world }) => {
      const networkSupported = walletConnectNetworkSupported(world.launch.network.kind);
      const enabled = networkSupported && world.settings.ui.walletConnectNetworks.includes(world.launch.network.dirName);
      const isConfigured = configured(world);
      const unlocked = world.lock.state === "unlocked" || world.lock.state === "unencrypted";
      const isActive = enabled && isConfigured && unlocked;
      return {
        enabled,
        configured: isConfigured,
        networkSupported,
        active: isActive,
        persistenceBlocked: isActive && stateOf(world).persistenceBlocked,
        saveFailed: isActive && stateOf(world).saveFailed,
      };
    },
    walletconnect_pair: ({ uri }, { world }) => {
      const st = active(world);
      if (!isPlausiblePairingUri(uri)) {
        throw fail("invalid WalletConnect URI: expected wc:<64-hex>@2?relay-protocol=irn&symKey=<64-hex>");
      }
      const topic = uri.trim().slice(3, 67).toLowerCase();
      const id = String(st.nextId++);
      const mainnet = world.launch.network.kind === "mainnet";
      st.proposals.push({
        handle: String(st.nextHandle++),
        id,
        pairingTopic: topic,
        name: mainnet ? "Fixture Dash Mainnet Dapp" : "Fixture Dash Testnet Dapp",
        description: mainnet
          ? "Mainnet dapp requesting DashPay identity access over WalletConnect v2."
          : "Testnet dapp requesting DashPay identity access over WalletConnect v2.",
        url: mainnet ? "https://mainnet-dapp.fixture.invalid" : "https://testnet-dapp.fixture.invalid",
        icon: mainnet ? "https://mainnet-dapp.fixture.invalid/icon.png" : "https://testnet-dapp.fixture.invalid/icon.png",
        verifyStatus: world.walletConnect?.verifyStatus ?? "unverified",
        chains: mainnet ? [DASHEVO_MAINNET_CHAIN, BIP122_MAINNET_CHAIN] : [DASHEVO_TESTNET_CHAIN, BIP122_TESTNET_CHAIN],
        methods: [METHOD_GET_IDENTITIES, METHOD_APP_CONNECT],
        expiresAt: Math.floor(Date.now() / 1000) + 300,
      });
      return { topic, relayProtocol: "irn" };
    },
    walletconnect_proposals: (_, { world }) => [...active(world).proposals],
    walletconnect_approve_proposal: ({ proposalHandle }, { world }) => {
      const st = active(world);
      const idx = st.proposals.findIndex((p) => p.handle === proposalHandle);
      if (idx < 0) throw fail("unknown proposal");
      const [proposal] = st.proposals.splice(idx, 1);
      const session: WalletConnectSession = {
        topic: `session-${proposal.id}-${proposal.pairingTopic.slice(0, 12)}`,
        name: proposal.name,
        description: proposal.description,
        url: proposal.url,
        icon: proposal.icon,
        expiry: Math.floor(Date.now() / 1000) + 7 * 86_400,
        chains: proposal.chains,
        methods: proposal.methods,
      };
      st.sessions.push(session);
      return session;
    },
    walletconnect_reject_proposal: ({ proposalHandle }, { world }) => {
      const st = active(world);
      const idx = st.proposals.findIndex((p) => p.handle === proposalHandle);
      if (idx < 0) throw fail("unknown proposal");
      st.proposals.splice(idx, 1);
      return null;
    },
    walletconnect_sessions: (_, { world }) => [...active(world).sessions],
    walletconnect_disconnect: ({ topic }, { world }) => {
      const st = active(world);
      const idx = st.sessions.findIndex((s) => s.topic === topic);
      if (idx < 0) throw fail("unknown session");
      st.sessions.splice(idx, 1);
      return null;
    },
    walletconnect_reset_saved_sessions: (_, { world }) => {
      const st = active(world);
      st.persistenceBlocked = false;
      return null;
    },
    walletconnect_retry_save: (_, { world }) => {
      active(world).saveFailed = false;
      return null;
    },
  };
}
