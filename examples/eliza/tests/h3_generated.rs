//! End-to-end generated-client and generated-server compatibility on native H3.
//!
//! No Hyper/TCP listener, handcrafted RPC envelopes, or generated-code edits.
#![cfg(feature = "h3")]

#[path = "../src/generated/connect/mod.rs"]
mod connect;
#[path = "../src/generated/buffa/mod.rs"]
mod proto;

use std::{
    net::{Ipv4Addr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use connect::connectrpc::eliza::v1::{ElizaService, ElizaServiceClient, ElizaServiceServer};
use connectrpc::{
    ConnectRpcService, Protocol, RequestContext, Response, ServiceRequest, ServiceResult,
    ServiceStream, StreamMessage,
    client::{ClientConfig, H3Client, MultipathNoqConnector},
    h3_server::{H3Server, MultipathNoqAcceptor},
};
use futures::StreamExt;
use h3_noq::noq;
use proto::connectrpc::eliza::v1::{
    ConverseRequest, ConverseResponse, IntroduceRequest, IntroduceResponse, SayRequest, SayResponse,
};

struct GeneratedEliza;

impl ElizaService for GeneratedEliza {
    async fn say(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, SayRequest>,
    ) -> ServiceResult<SayResponse> {
        Response::ok(SayResponse {
            sentence: format!("hello {}", request.sentence),
            ..Default::default()
        })
    }

    async fn introduce(
        &self,
        _ctx: RequestContext,
        request: ServiceRequest<'_, IntroduceRequest>,
    ) -> ServiceResult<ServiceStream<IntroduceResponse>> {
        let name = request.name.to_owned();
        Response::stream_ok(futures::stream::iter(["welcome", "ready"].map(|word| {
            Ok(IntroduceResponse {
                sentence: format!("{word} {name}"),
                ..Default::default()
            })
        })))
    }

    async fn converse(
        &self,
        _ctx: RequestContext,
        requests: ServiceStream<StreamMessage<ConverseRequest>>,
    ) -> ServiceResult<ServiceStream<ConverseResponse>> {
        Response::stream_ok(requests.map(|message| {
            message.map(|message| ConverseResponse {
                sentence: format!("heard {}", message.sentence()),
                ..Default::default()
            })
        }))
    }
}

#[tokio::test]
async fn generated_eliza_rpc_methods_run_on_authenticated_multipath_h3() {
    // Loopback aliases provide distinct QUIC paths reaching one UDP listener.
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
        .expect("unique server transport")
        .max_concurrent_multipath_paths(2);
    let server_endpoint =
        noq::Endpoint::server(server_config, SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
            .expect("server endpoint");
    let port = server_endpoint
        .local_addr()
        .expect("server local address")
        .port();
    let primary = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let secondary = SocketAddr::from((Ipv4Addr::new(127, 0, 0, 2), port));

    // The code-generated dispatcher is the actual HTTP/3 service.
    let server = tokio::spawn(async move {
        H3Server::new(MultipathNoqAcceptor::new(server_endpoint))
            .serve(ConnectRpcService::new(ElizaServiceServer::new(
                GeneratedEliza,
            )))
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

    let endpoint = noq::Endpoint::client(SocketAddr::from((Ipv4Addr::UNSPECIFIED, 0)))
        .expect("client endpoint");
    endpoint.set_default_client_config(client_config);
    let connector = MultipathNoqConnector::new(
        endpoint,
        primary,
        "localhost",
        vec![noq::FourTuple::from(secondary)],
    )
    .expect("validated multipath connector");
    let origin: http::Uri = format!("https://localhost:{port}")
        .parse()
        .expect("HTTPS origin");
    let transport = H3Client::new(connector, origin.clone()).expect("H3 client");

    // Exercise both Connect and gRPC framing through the same generated API.
    tokio::time::timeout(Duration::from_secs(20), async {
        for protocol in [Protocol::Grpc, Protocol::Connect] {
            let client = ElizaServiceClient::new(
                transport.clone(),
                ClientConfig::new(origin.clone()).with_protocol(protocol),
            );

            let response = client
                .say(SayRequest {
                    sentence: "Ada".to_owned(),
                    ..Default::default()
                })
                .await
                .expect("generated unary");
            assert_eq!(response.view().sentence, "hello Ada");

            let mut intros = client
                .introduce(IntroduceRequest {
                    name: "Ada".to_owned(),
                    ..Default::default()
                })
                .await
                .expect("generated server stream");
            assert_eq!(
                intros
                    .message()
                    .await
                    .expect("first introduction")
                    .expect("first introduction missing")
                    .view()
                    .sentence,
                "welcome Ada"
            );
            assert_eq!(
                intros
                    .message()
                    .await
                    .expect("second introduction")
                    .expect("second introduction missing")
                    .view()
                    .sentence,
                "ready Ada"
            );
            assert!(
                intros
                    .message()
                    .await
                    .expect("end of introductions")
                    .is_none()
            );

            let mut conversation = client.converse().await.expect("generated bidi stream");
            conversation
                .send(ConverseRequest {
                    sentence: "testing".to_owned(),
                    ..Default::default()
                })
                .await
                .expect("generated bidi send");
            let reply = conversation
                .message()
                .await
                .expect("generated bidi receive")
                .expect("generated bidi response missing");
            assert_eq!(reply.view().sentence, "heard testing");
            conversation.close_send();
            assert!(
                conversation
                    .message()
                    .await
                    .expect("bidi end-of-stream")
                    .is_none()
            );
        }
    })
    .await
    .expect("generated RPCs timed out over multipath H3");

    server.abort();
    let _ = server.await;
}
