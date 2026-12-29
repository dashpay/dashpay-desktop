//! Minimal outbound Dash P2P sessions (DESIGN-opus §1.4 `dw-p2p`).
//!
//! dash-spv owns the block/filter/masternode-list sync and its peer pool.
//! CoinJoin and governance need their own connections: CoinJoin talks to the
//! session masternode (`dsa`/`dsi`/`dss`/…) and listens for `dsq` queues, and
//! governance pulls objects and votes from full-node peers (`govsync`).
//! DESIGN.md R2 chose our own crate over an upstream tap into the dash-spv
//! pool.
//!
//! Owner: R1. Consumers: `dw-coinjoin` through the engine, and
//! `dw-governance` (MG-02 moves its govsync onto [`Session`]).
//!
//! Modules:
//! - [`commands`]: the wire command names this crate passes through.
//! - [`codec`]: message framing; payloads stay bytes.
//! - [`session`]: one outbound TCP session (version/verack handshake with
//!   optional `senddsq`, ping/pong, reader/writer tasks, send rate limit,
//!   clean close).
//! - [`peers`]: picking masternodes/full nodes from a masternode-list
//!   snapshot, with the "recently used" ring CoinJoin needs.
//! - [`testing`]: an in-process mock peer for tests.
//!
//! Not built: `proxy` (SOCKS5) waits for SPV proxy support (U1); until then
//! these sessions connect directly, as dash-spv does.
//!
//! Public API (docs/contracts/m3-engine.md §6):
//! [`Session::connect`]`(addr, network, SessionConfig)`, [`Session::send`]`(command,
//! payload)`, [`Session::subscribe`]`(commands)` → a receiver of
//! [`Message`]`{ command, payload }`, [`Session::close`], and
//! [`PeerPicker`]`::{masternodes, full_nodes}` over a snapshot of the list.

pub mod codec;
pub mod commands;
pub mod peers;
pub mod session;
pub mod testing;

pub use peers::{PeerEntry, PeerPicker};
pub use session::{
    COINJOIN_PROTOCOL_VERSION, Credit, Delivery, MIN_PEER_PROTO_VERSION, Message, P2pError,
    PeerVersion, Session, SessionConfig, serialize,
};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::MockPeer;
    use dashcore::Network;
    use std::time::Duration;

    #[tokio::test]
    async fn handshake_send_subscribe_and_close() {
        let peer = MockPeer::bind(Network::Regtest).await.unwrap();
        let addr = peer.addr();
        let server = tokio::spawn(async move {
            let mut conn = peer.accept().await.unwrap();
            assert_eq!(conn.client_version.version, COINJOIN_PROTOCOL_VERSION);
            // senddsq true right after the handshake.
            let dsq = conn.recv().await.unwrap();
            assert_eq!(dsq.command, commands::SENDDSQUEUE);
            assert_eq!(dsq.payload, vec![1]);
            let dsa = conn.recv().await.unwrap();
            assert_eq!(dsa.command, "dsa");
            conn.send("ping", &42u64.to_le_bytes()).await.unwrap();
            conn.send("dssu", &[9, 9]).await.unwrap();
            // The client answers the ping without the subscriber seeing it.
            let pong = conn.recv_command("pong").await.unwrap();
            assert_eq!(pong.payload, 42u64.to_le_bytes());
            conn
        });
        let config = SessionConfig {
            want_dsq: true,
            ..SessionConfig::default()
        };
        let session = Session::connect(addr, Network::Regtest, config)
            .await
            .unwrap();
        assert_eq!(session.peer_version().version, testing::MOCK_PEER_VERSION);
        assert_eq!(session.common_version(), COINJOIN_PROTOCOL_VERSION);
        let mut rx = session.subscribe(&["dssu"]);
        session.send("dsa", vec![1, 2, 3]).await.unwrap();
        let got = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(got.command, "dssu");
        assert_eq!(got.payload, vec![9, 9]);
        let conn = server.await.unwrap();
        session.close();
        assert!(session.is_closed());
        assert!(rx.recv().await.is_none());
        assert!(matches!(
            session.send("dsa", vec![]).await,
            Err(P2pError::Closed(_))
        ));
        conn.shutdown().await;
    }

    /// A bounded subscription stops the reads while its reader is behind,
    /// so a slow reader gets every frame in order without the session
    /// queueing them; frames whose credits are kept past the byte budget
    /// close the session.
    #[tokio::test]
    async fn bounded_subscriptions_push_back_then_close_past_their_budget() {
        let peer = MockPeer::bind(Network::Regtest).await.unwrap();
        let addr = peer.addr();
        let server = tokio::spawn(async move {
            let mut conn = peer.accept().await.unwrap();
            conn.recv_command("dsa").await.unwrap();
            for i in 0..200u8 {
                conn.send("dssu", &[i; 600]).await.unwrap();
            }
            conn
        });
        let session = Session::connect(addr, Network::Regtest, SessionConfig::default())
            .await
            .unwrap();
        // 2 frames queued, and the bytes of those and the one the reader
        // waits to queue (600 + the 24-byte header each).
        let mut rx = session.subscribe_bounded(&["dssu"], 2, 3 * 624);
        session.send("dsa", vec![]).await.unwrap();
        for i in 0..200u8 {
            if i % 50 == 0 {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let d = rx.recv().await.unwrap();
            assert_eq!(d.message.payload, vec![i; 600]);
        }
        assert!(!session.is_closed());
        let conn = server.await.unwrap();

        // Kept credits: the third 600-byte frame passes 1,500 bytes.
        let peer = MockPeer::bind(Network::Regtest).await.unwrap();
        let addr = peer.addr();
        let server = tokio::spawn(async move {
            let mut conn = peer.accept().await.unwrap();
            conn.recv_command("dsa").await.unwrap();
            for _ in 0..3 {
                conn.send("dssu", &[0; 600]).await.unwrap();
            }
            conn
        });
        let other = Session::connect(addr, Network::Regtest, SessionConfig::default())
            .await
            .unwrap();
        let mut rx = other.subscribe_bounded(&["dssu"], 64, 1_500);
        other.send("dsa", vec![]).await.unwrap();
        let kept = [rx.recv().await.unwrap(), rx.recv().await.unwrap()];
        tokio::time::timeout(Duration::from_secs(5), other.closed())
            .await
            .unwrap();
        assert!(rx.recv().await.is_none());
        drop(kept);
        server.await.unwrap().shutdown().await;
        conn.shutdown().await;
    }

    /// A pong carries the ping's 8-byte nonce and nothing else; a ping
    /// without a whole nonce gets no pong.
    #[tokio::test]
    async fn a_pong_echoes_only_the_nonce() {
        let peer = MockPeer::bind(Network::Regtest).await.unwrap();
        let addr = peer.addr();
        let server = tokio::spawn(async move {
            let mut conn = peer.accept().await.unwrap();
            let mut long = vec![0xab; codec::MAX_PAYLOAD];
            long[..8].copy_from_slice(&1u64.to_le_bytes());
            conn.send("ping", &long).await.unwrap();
            let first = conn.recv_command("pong").await.unwrap();
            conn.send("ping", &[7; 7]).await.unwrap();
            conn.send("ping", &2u64.to_le_bytes()).await.unwrap();
            let second = conn.recv_command("pong").await.unwrap();
            (first.payload, second.payload)
        });
        let _session = Session::connect(addr, Network::Regtest, SessionConfig::default())
            .await
            .unwrap();
        let (first, second) = tokio::time::timeout(Duration::from_secs(30), server)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(first.len(), 8);
        assert_eq!(first, 1u64.to_le_bytes());
        assert_eq!(second, 2u64.to_le_bytes());
    }

    #[tokio::test]
    async fn counts_bytes_received() {
        let peer = MockPeer::bind(Network::Regtest).await.unwrap();
        let addr = peer.addr();
        let server = tokio::spawn(async move {
            let mut conn = peer.accept().await.unwrap();
            conn.send("ping", &7u64.to_le_bytes()).await.unwrap();
            conn.send("dssu", &[0; 100]).await.unwrap();
            conn
        });
        let session = Session::connect(addr, Network::Regtest, SessionConfig::default())
            .await
            .unwrap();
        let mut rx = session.subscribe(&["dssu"]);
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap();
        // Two frames after the handshake: the ping (8) and the dssu (100).
        assert_eq!(session.bytes_received(), 2 * 24 + 8 + 100);
        server.await.unwrap().shutdown().await;
    }

    #[tokio::test]
    async fn a_silent_peer_is_closed_after_the_idle_timeout() {
        let peer = MockPeer::bind(Network::Regtest).await.unwrap();
        let addr = peer.addr();
        let server = tokio::spawn(async move { peer.accept().await.unwrap() });
        let config = SessionConfig {
            ping_interval: Duration::from_millis(200),
            idle_timeout: Duration::from_secs(1),
            ..SessionConfig::default()
        };
        let session = Session::connect(addr, Network::Regtest, config)
            .await
            .unwrap();
        let mut rx = session.subscribe(&[]);
        // The peer neither reads nor writes: no pong comes back.
        let _conn = server.await.unwrap();
        tokio::time::timeout(Duration::from_secs(5), session.closed())
            .await
            .unwrap();
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn try_send_closes_a_session_whose_peer_stops_reading() {
        let peer = MockPeer::bind(Network::Regtest).await.unwrap();
        let addr = peer.addr();
        let server = tokio::spawn(async move { peer.accept().await.unwrap() });
        let config = SessionConfig {
            send_queue: 4,
            send_rate_per_sec: 1,
            ..SessionConfig::default()
        };
        let session = Session::connect(addr, Network::Regtest, config)
            .await
            .unwrap();
        let _conn = server.await.unwrap();
        // One frame a second leaves the queue: the fifth or sixth send in a
        // row finds it full and closes the session instead of waiting.
        let sent = (0..8)
            .take_while(|_| session.try_send("dsa", vec![0; 8]).is_ok())
            .count();
        assert!((4..=6).contains(&sent), "{sent}");
        assert!(session.is_closed());
        assert!(matches!(
            session.try_send("dsa", vec![]),
            Err(P2pError::Closed(_))
        ));
    }

    #[tokio::test]
    async fn peer_close_ends_subscriptions() {
        let peer = MockPeer::bind(Network::Regtest).await.unwrap();
        let addr = peer.addr();
        let server = tokio::spawn(async move { peer.accept().await.unwrap() });
        let session = Session::connect(addr, Network::Regtest, SessionConfig::default())
            .await
            .unwrap();
        let mut rx = session.subscribe(&[]);
        server.await.unwrap().shutdown().await;
        tokio::time::timeout(Duration::from_secs(5), session.closed())
            .await
            .unwrap();
        assert!(rx.recv().await.is_none());
    }

    #[tokio::test]
    async fn refuses_old_peers_and_wrong_networks() {
        let peer = MockPeer::bind_with_version(Network::Regtest, 70220)
            .await
            .unwrap();
        let addr = peer.addr();
        tokio::spawn(async move {
            let _ = peer.accept().await;
        });
        let err = Session::connect(addr, Network::Regtest, SessionConfig::default())
            .await
            .unwrap_err();
        assert!(matches!(err, P2pError::PeerTooOld { version: 70220, .. }));

        let peer = MockPeer::bind(Network::Testnet).await.unwrap();
        let addr = peer.addr();
        tokio::spawn(async move {
            let _ = peer.accept().await;
        });
        let config = SessionConfig {
            handshake_timeout: Duration::from_secs(2),
            ..SessionConfig::default()
        };
        let err = Session::connect(addr, Network::Regtest, config)
            .await
            .unwrap_err();
        assert!(matches!(err, P2pError::Handshake { .. }), "{err:?}");
    }

    #[tokio::test]
    async fn connect_failure_is_reported() {
        // Bind and drop to get a port nothing listens on.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        drop(l);
        let err = Session::connect(addr, Network::Regtest, SessionConfig::default())
            .await
            .unwrap_err();
        assert!(matches!(err, P2pError::Connect { .. }));
    }
}
