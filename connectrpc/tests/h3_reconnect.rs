//! Reconnect a native multipath HTTP/3 client after its peer closes QUIC.
//!
//! The test captures the accepted noq handle through a minimal test acceptor;
//! it does not modify production transport APIs or any vendored dependencies.
#![cfg(feature = "h3")]

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use bytes::Bytes;
use connectrpc::{
    ConnectRpcService, RequestContext, Response, Router,
    client::{ClientTransport, H3Client, MultipathNoqConnector, full_body},
    h3_server::H3Server,
    handler_fn,
};
use futures::StreamExt;
use h3_noq::noq;
use h3_util::server::H3Acceptor;
use http::{Request, StatusCode};
use http_body_util::BodyExt;
use tokio::sync::mpsc;

/// Capture connections after the server observes an established secondary path.
/// The already-tested MultipathNoqAcceptor is not modified for instrumentation.
struct RecordingAcceptor {
    endpoint: noq::Endpoint,
    accepted: mpsc::UnboundedSender<(noq::Connection, noq::PathId)>,
}

impl H3Acceptor for RecordingAcceptor {
    type CONN = h3_noq::Connection;
    type OS = h3_noq::OpenStreams;
    type SS = h3_noq::SendStream<Bytes>;
    type RS = h3_noq::RecvStream;
    type BS = h3_noq::BidiStream<Bytes>;

    async fn accept(&mut self) -> Result<Option<Self::CONN>, h3_util::Error> {
        while let Some(incoming) = self.endpoint.accept().await {
            let conn = match incoming.await {
                Ok(conn) => conn,
                Err(_) => continue,
            };
            if !conn.is_multipath_enabled() {
                conn.close(0u32.into(), b"multipath required");
                continue;
            }

            let mut events = conn.path_events();
            let validated = tokio::time::timeout(Duration::from_secs(10), async {
                while let Some(event) = events.next().await {
                    if let Ok(noq::PathEvent::Established { id, .. }) = event
                        && id != noq::PathId::ZERO
                    {
                        return Some(id);
                    }
                }
                None
            })
            .await
            .ok()
            .flatten();
            let Some(secondary_path_id) = validated else {
                conn.close(0u32.into(), b"secondary path required");
                continue;
            };
            if self
                .accepted
                .send((conn.clone(), secondary_path_id))
                .is_err()
            {
                conn.close(0u32.into(), b"test receiver closed");
                return Ok(None);
            }
            return Ok(Some(h3_noq::Connection::new(conn)));
        }
        Ok(None)
    }
}

#[tokio::test]
async fn same_h3_client_recovers_from_remote_close_and_secondary_path_loss() {
    let cert = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()])
        .expect("test TLS certificate");
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
    let certificate: rustls::pki_types::CertificateDer<'static> = cert.cert.into();

    let mut server_tls = rustls::ServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(vec![certificate.clone()], key.into())
        .expect("server TLS");
    server_tls.alpn_protocols = vec![b"h3".to_vec()];
    let mut server_config = noq::ServerConfig::with_crypto(Arc::new(
        noq::crypto::rustls::QuicServerConfig::try_from(server_tls).expect("QUIC server TLS"),
    ));
    Arc::get_mut(&mut server_config.transport)
        .expect("unique transport configuration")
        .max_concurrent_multipath_paths(2);
    let server_endpoint =
        noq::Endpoint::server(server_config, SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
            .expect("server QUIC endpoint");
    let port = server_endpoint
        .local_addr()
        .expect("server UDP socket")
        .port();
    let primary = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let secondary = SocketAddr::from((Ipv4Addr::new(127, 0, 0, 2), port));

    let (observed, mut accepted) = mpsc::unbounded_channel();
    let router = Router::new().route(
        "svc",
        "Echo",
        handler_fn(|_ctx: RequestContext, _request: buffa_types::Empty| async {
            Response::ok(buffa_types::Empty::default())
        }),
    );
    let server = tokio::spawn(async move {
        H3Server::new(RecordingAcceptor {
            endpoint: server_endpoint,
            accepted: observed,
        })
        .serve(ConnectRpcService::new(router))
        .await
    });

    let mut roots = rustls::RootCertStore::empty();
    roots.add(certificate).expect("trust test certificate");
    let mut client_tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    client_tls.alpn_protocols = vec![b"h3".to_vec()];
    let mut client_config = noq::ClientConfig::new(Arc::new(
        noq::crypto::rustls::QuicClientConfig::try_from(client_tls).expect("client QUIC TLS"),
    ));
    let mut transport = noq::TransportConfig::default();
    transport.max_concurrent_multipath_paths(2);
    client_config.transport_config(Arc::new(transport));
    let client_endpoint = noq::Endpoint::client(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
        .expect("client QUIC endpoint");
    client_endpoint.set_default_client_config(client_config);
    let connector = MultipathNoqConnector::new(
        client_endpoint,
        primary,
        "localhost",
        vec![noq::FourTuple::from(secondary)],
    )
    .expect("multipath connector");
    let client = H3Client::new(
        connector,
        format!("https://localhost:{port}")
            .parse()
            .expect("HTTPS origin"),
    )
    .expect("HTTP/3 client");

    let first = tokio::time::timeout(Duration::from_secs(15), client.send(echo_request(port)))
        .await
        .expect("initial RPC timed out")
        .expect("initial RPC failed");
    assert_eq!(first.status(), StatusCode::OK);
    assert!(
        first
            .into_body()
            .collect()
            .await
            .expect("initial response body")
            .to_bytes()
            .is_empty()
    );

    let (initial_connection, _initial_secondary) =
        tokio::time::timeout(Duration::from_secs(5), accepted.recv())
            .await
            .expect("first accepted connection missing")
            .expect("server did not record first connection");
    // Remote close kills a validated two-path QUIC session. Its cached HTTP/3
    // request sender must not poison later calls on the SAME H3Client handle.
    initial_connection.close(0u32.into(), b"intentional reconnect test");
    tokio::time::timeout(Duration::from_secs(5), initial_connection.closed())
        .await
        .expect("first QUIC connection did not close");

    await_reconnected_echo(&client, port).await;

    let (replacement, secondary_path_id) =
        tokio::time::timeout(Duration::from_secs(5), accepted.recv())
            .await
            .expect("no replacement QUIC connection accepted")
            .expect("server did not record reconnect");
    assert_ne!(
        initial_connection.stable_id(),
        replacement.stable_id(),
        "the request must use a new authenticated QUIC session"
    );

    // Independently inject path failure on that new multipath session.
    // The production client's path monitor must retire the QUIC connection
    // when the server abandons its secondary path. No new H3Client is built.
    replacement
        .path(secondary_path_id)
        .expect("validated secondary server path")
        .close()
        .expect("inject secondary path abandonment");
    tokio::time::timeout(Duration::from_secs(5), replacement.closed())
        .await
        .expect("client did not fail-close after secondary path loss");

    await_reconnected_echo(&client, port).await;
    let (third_connection, _) = tokio::time::timeout(Duration::from_secs(5), accepted.recv())
        .await
        .expect("no third QUIC connection accepted")
        .expect("server did not record path-loss reconnect");
    assert_ne!(
        replacement.stable_id(),
        third_connection.stable_id(),
        "path-loss recovery must establish a new authenticated session"
    );

    server.abort();
    let _ = server.await;
}

/// New, side-effect-free calls; never silently replay an interrupted RPC.
async fn await_reconnected_echo(client: &H3Client, port: u16) {
    let recovered = tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            match tokio::time::timeout(Duration::from_secs(3), client.send(echo_request(port)))
                .await
            {
                Ok(Ok(response)) => break response,
                Ok(Err(_)) | Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    })
    .await
    .expect("same H3Client did not reconnect within 15 seconds");
    assert_eq!(recovered.status(), StatusCode::OK);
    assert!(
        recovered
            .into_body()
            .collect()
            .await
            .expect("recovered RPC body")
            .to_bytes()
            .is_empty()
    );
}

fn echo_request(port: u16) -> Request<connectrpc::client::ClientBody> {
    Request::post(format!("https://localhost:{port}/svc/Echo"))
        .header("content-type", "application/proto")
        .body(full_body(Bytes::new()))
        .expect("Connect unary request")
}
