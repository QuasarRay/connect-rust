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
    sync::Arc,
    time::Duration,
};

use bytes::Bytes;
use connectrpc::{
    ConnectRpcService, RequestContext, Response, Router,
    client::{ClientTransport, H3Client, MultipathNoqConnector, full_body},
    h3_server::{H3Server, MultipathNoqAcceptor},
    handler_fn,
};
use h3_noq::noq;
use http::{Request, StatusCode};
use http_body_util::BodyExt;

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

    let router = Router::new().route(
        "svc",
        "Echo",
        handler_fn(|_ctx: RequestContext, _request: buffa_types::Empty| async {
            Response::ok(buffa_types::Empty::default())
        }),
    );
    let server = tokio::spawn(async move {
        H3Server::new(MultipathNoqAcceptor::new(endpoint))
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
        noq::crypto::rustls::QuicClientConfig::try_from(client_tls).expect("QUIC client TLS"),
    ));
    let mut transport = noq::TransportConfig::default();
    transport.max_concurrent_multipath_paths(2);
    client_config.transport_config(Arc::new(transport));
    let client_endpoint = noq::Endpoint::client(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
        .expect("client endpoint");
    client_endpoint.set_default_client_config(client_config);

    let connector = MultipathNoqConnector::new(
        client_endpoint,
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

    server.abort();
    let _ = server.await;
}
