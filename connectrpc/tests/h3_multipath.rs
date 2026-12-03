//! End-to-end HTTP/3 smoke test over real TLS and two validated noq paths.
//!
//! This test deliberately uses the native H3Client/H3Server pair, not Hyper's
//! TCP server or the legacy HTTP/2 conformance harness.
#![cfg(all(
    feature = "server",
    feature = "client",
    feature = "server-tls",
    feature = "client-tls"
))]

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use bytes::Bytes;
use connectrpc::{
    ConnectError, ConnectRpcService, RequestContext, Response, Router, ServiceStream,
    bidi_streaming_handler_fn,
    client::{ClientTransport, H3Client, MultipathNoqConnector, full_body},
    client_streaming_handler_fn,
    h3_server::{H3Server, MultipathNoqAcceptor},
    handler_fn, streaming_handler_fn,
};
use futures::StreamExt;
use h3_noq::noq;
use http::{Request, StatusCode};
use http_body::Frame;
use http_body_util::{BodyExt, Collected, StreamBody};

#[tokio::test]
async fn authenticated_multipath_http3_delivers_a_unary_rpc() {
    // Loopback 127.0.0.1 and 127.0.0.2 reach the same wildcard-bound UDP
    // endpoint while remaining distinct remote addresses for multipath.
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
        .expect("unique transport config")
        .max_concurrent_multipath_paths(2);

    let endpoint =
        noq::Endpoint::server(server_config, SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
            .expect("server endpoint");
    let port = endpoint.local_addr().expect("server socket").port();
    let primary = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let secondary = SocketAddr::from((Ipv4Addr::new(127, 0, 0, 2), port));

    let messages_seen = Arc::new(AtomicUsize::new(0));
    let client_messages_seen = Arc::clone(&messages_seen);
    let router = Router::new()
        .route(
            "svc",
            "Echo",
            handler_fn(|_ctx: RequestContext, _request: buffa_types::Empty| async {
                Response::ok(buffa_types::Empty::default())
            }),
        )
        .route_server_stream(
            "svc",
            "ServerStream",
            streaming_handler_fn(|_ctx: RequestContext, _request: buffa_types::Empty| async {
                let responses: ServiceStream<buffa_types::Empty> = Box::pin(futures::stream::iter(
                    (0..3).map(|_| Ok(buffa_types::Empty::default())),
                ));
                Response::ok(responses)
            }),
        )
        .route_client_stream(
            "svc",
            "ClientStream",
            client_streaming_handler_fn(
                move |_ctx: RequestContext, mut messages: ServiceStream<buffa_types::Empty>| {
                    let messages_seen = Arc::clone(&client_messages_seen);
                    async move {
                        let mut count = 0;
                        while let Some(message) = messages.next().await {
                            message?;
                            count += 1;
                        }
                        messages_seen.store(count, Ordering::SeqCst);
                        Response::ok(buffa_types::Empty::default())
                    }
                },
            ),
        )
        .route_bidi_stream(
            "svc",
            "Bidi",
            bidi_streaming_handler_fn(
                |_ctx: RequestContext, messages: ServiceStream<buffa_types::Empty>| async move {
                    let replies: ServiceStream<buffa_types::Empty> = Box::pin(
                        messages.map(|result| result.map(|_| buffa_types::Empty::default())),
                    );
                    Response::ok(replies)
                },
            ),
        );
    let server = tokio::spawn(async move {
        H3Server::new(MultipathNoqAcceptor::new(endpoint))
            .serve(ConnectRpcService::new(router))
            .await
    });

    let mut roots = rustls::RootCertStore::empty();
    roots.add(certificate).expect("trust test certificate");

    // A client that proposes only h2 must fail QUIC/TLS ALPN negotiation,
    // without terminating the HTTP/3 server's accept loop. A valid client
    // connects immediately afterward and exercises the whole RPC suite.
    let mut incompatible_tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots.clone())
        .with_no_client_auth();
    incompatible_tls.alpn_protocols = vec![b"h2".to_vec()];
    let incompatible_config = noq::ClientConfig::new(Arc::new(
        noq::crypto::rustls::QuicClientConfig::try_from(incompatible_tls)
            .expect("incompatible QUIC TLS config"),
    ));
    let incompatible_endpoint = noq::Endpoint::client(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
        .expect("incompatible client endpoint");
    incompatible_endpoint.set_default_client_config(incompatible_config);
    assert!(
        incompatible_endpoint
            .connect(primary, "localhost")
            .expect("begin incompatible handshake")
            .await
            .is_err(),
        "the server must reject h2 ALPN over QUIC"
    );

    let mut client_tls = rustls::ClientConfig::builder()
        .with_root_certificates(roots)
        .with_no_client_auth();
    client_tls.alpn_protocols = vec![b"h3".to_vec()];
    let mut client_config = noq::ClientConfig::new(Arc::new(
        noq::crypto::rustls::QuicClientConfig::try_from(client_tls).expect("QUIC client TLS"),
    ));
    let mut transport = noq::TransportConfig::default();
    transport.max_concurrent_multipath_paths(2);
    client_config.transport_config(Arc::new(transport));
    let client_endpoint = noq::Endpoint::client(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
        .expect("client endpoint");
    client_endpoint.set_default_client_config(client_config);

    let connector = MultipathNoqConnector::new(
        client_endpoint.clone(),
        primary,
        "localhost",
        vec![noq::FourTuple::from(secondary)],
    )
    .expect("multipath connector");
    let origin = format!("https://localhost:{port}")
        .parse()
        .expect("HTTPS origin");
    let client = H3Client::new(connector, origin).expect("HTTP/3 client");

    let request = Request::post(format!("https://localhost:{port}/svc/Echo"))
        .header("content-type", "application/proto")
        .body(full_body(Bytes::new()))
        .expect("Connect unary request");

    let response = tokio::time::timeout(Duration::from_secs(15), client.send(request))
        .await
        .expect("multipath HTTP/3 RPC timed out")
        .expect("multipath HTTP/3 RPC failed");
    assert_eq!(response.status(), StatusCode::OK);
    let response_bytes = response
        .into_body()
        .collect()
        .await
        .expect("HTTP/3 response body")
        .to_bytes();
    assert!(response_bytes.is_empty(), "Empty protobuf response");

    // gRPC must also preserve the five-byte message envelope and status
    // trailers over HTTP/3; TCP/HTTP/2 is never involved.
    let grpc_request = Request::post(format!("https://localhost:{port}/svc/Echo"))
        .header("content-type", "application/grpc+proto")
        .header("te", "trailers")
        .body(full_body(Bytes::from_static(&[0, 0, 0, 0, 0])))
        .expect("gRPC request");
    let grpc_response = tokio::time::timeout(Duration::from_secs(15), client.send(grpc_request))
        .await
        .expect("gRPC HTTP/3 request timed out")
        .expect("gRPC HTTP/3 request failed");
    assert_eq!(grpc_response.status(), StatusCode::OK);
    let grpc_body = grpc_response
        .into_body()
        .collect()
        .await
        .expect("gRPC HTTP/3 response body");
    let status = grpc_body
        .trailers()
        .and_then(|trailers| trailers.get("grpc-status"))
        .expect("gRPC status trailer")
        .to_str()
        .expect("gRPC status as text");
    assert_eq!(status, "0");
    assert_eq!(grpc_body.to_bytes().as_ref(), &[0, 0, 0, 0, 0]);

    // Server streaming returns three distinct message envelopes.
    let server_stream = Request::post(format!("https://localhost:{port}/svc/ServerStream"))
        .header("content-type", "application/grpc+proto")
        .header("te", "trailers")
        .body(full_body(Bytes::from_static(&[0, 0, 0, 0, 0])))
        .expect("server-streaming request");
    let streamed_response =
        tokio::time::timeout(Duration::from_secs(15), client.send(server_stream))
            .await
            .expect("server-streaming HTTP/3 timed out")
            .expect("server-streaming HTTP/3 failed");
    assert_eq!(streamed_response.status(), StatusCode::OK);
    let body = streamed_response
        .into_body()
        .collect()
        .await
        .expect("server-streaming response body");
    assert_grpc_empty_messages(body, 3);

    // Split three inbound envelopes across unrelated HTTP DATA boundaries.
    // The first message's five-byte header spans two frames.
    let chunks = [
        Bytes::from_static(&[0, 0]),
        Bytes::from_static(&[0, 0, 0, 0, 0, 0, 0]),
        Bytes::from_static(&[0, 0, 0, 0, 0, 0]),
    ];
    let inbound = StreamBody::new(futures::stream::iter(
        chunks
            .into_iter()
            .map(|chunk| Ok::<_, ConnectError>(Frame::data(chunk))),
    ));
    let inbound = BodyExt::boxed(inbound);
    let client_stream = Request::post(format!("https://localhost:{port}/svc/ClientStream"))
        .header("content-type", "application/grpc+proto")
        .header("te", "trailers")
        .body(inbound)
        .expect("client-streaming request");
    let aggregated = tokio::time::timeout(Duration::from_secs(15), client.send(client_stream))
        .await
        .expect("client-streaming HTTP/3 timed out")
        .expect("client-streaming HTTP/3 failed");
    assert_eq!(aggregated.status(), StatusCode::OK);
    assert_grpc_empty_messages(
        aggregated
            .into_body()
            .collect()
            .await
            .expect("client-streaming response body"),
        1,
    );
    assert_eq!(messages_seen.load(Ordering::SeqCst), 3);

    // Bidirectional streaming receives and returns multiple framed messages.
    let bidi = Request::post(format!("https://localhost:{port}/svc/Bidi"))
        .header("content-type", "application/grpc+proto")
        .header("te", "trailers")
        .body(full_body(Bytes::from_static(&[
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ])))
        .expect("bidirectional streaming request");
    let replies = tokio::time::timeout(Duration::from_secs(15), client.send(bidi))
        .await
        .expect("bidirectional HTTP/3 timed out")
        .expect("bidirectional HTTP/3 failed");
    assert_eq!(replies.status(), StatusCode::OK);
    assert_grpc_empty_messages(
        replies
            .into_body()
            .collect()
            .await
            .expect("bidirectional HTTP/3 response body"),
        2,
    );

    // Fault injection: a separate connection negotiates two QUIC paths,
    // then deliberately abandons its secondary path. The server must
    // terminate that connection instead of accepting single-path fallback.
    let fault_conn = client_endpoint
        .connect(primary, "localhost")
        .expect("start fault-injection connection")
        .await
        .expect("complete fault-injection handshake");
    assert!(fault_conn.is_multipath_enabled());
    let secondary_path = tokio::time::timeout(Duration::from_secs(8), async {
        loop {
            match fault_conn
                .open_path_ensure(noq::FourTuple::from(secondary), noq::PathStatus::Available)
                .await
            {
                Ok(path) => break path,
                Err(noq::PathError::RemoteCidsExhausted | noq::PathError::MaxPathIdReached) => {
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                Err(error) => panic!("secondary path failed permanently: {error}"),
            }
        }
    })
    .await
    .expect("secondary QUIC path validation timed out");
    assert_ne!(secondary_path.id(), noq::PathId::ZERO);

    // Allow the server acceptor to observe the Established event and install
    // its fail-close monitor before injecting PATH_ABANDON.
    tokio::time::sleep(Duration::from_millis(500)).await;
    secondary_path.close().expect("abandon secondary QUIC path");
    tokio::time::timeout(Duration::from_secs(5), fault_conn.closed())
        .await
        .expect("server must close a connection that falls below two paths");

    // The failed connection must not interfere with other authenticated
    // HTTP/3 sessions served by the same listener.
    let survivor = Request::post(format!("https://localhost:{port}/svc/Echo"))
        .header("content-type", "application/proto")
        .body(full_body(Bytes::new()))
        .expect("surviving RPC");
    let surviving_response = tokio::time::timeout(Duration::from_secs(5), client.send(survivor))
        .await
        .expect("surviving HTTP/3 RPC timed out")
        .expect("surviving HTTP/3 RPC failed");
    assert_eq!(surviving_response.status(), StatusCode::OK);

    server.abort();
    let _ = server.await;
}

fn assert_grpc_empty_messages(body: Collected<Bytes>, count: usize) {
    let status = body
        .trailers()
        .and_then(|trailers| trailers.get("grpc-status"))
        .expect("gRPC streaming response status")
        .to_str()
        .expect("gRPC status must be UTF-8");
    assert_eq!(status, "0");
    assert_eq!(
        body.to_bytes(),
        Bytes::from(vec![0u8; 5 * count]),
        "unexpected gRPC message envelopes"
    );
}
