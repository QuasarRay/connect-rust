//! HTTP/3 server driver for the native multipath noq backend.
//!
//! This bridges the existing ConnectRpcService Tower interface directly into
//! the h3 server, reusing h3-util's HTTP body and trailer conversion.

use std::{collections::HashSet, time::Duration};

use bytes::Bytes;
use futures::StreamExt;
use h3_util::{
    server::H3Acceptor,
    server_body::{H3IncomingServer, send_h3_server_body},
};
use http::{Request, Response};
use tower::ServiceExt;

use crate::{ConnectRpcService, dispatcher::Dispatcher};

/// Accepts noq connections only when a distinct secondary path establishes.
///
/// The caller is responsible for configuring the noq endpoint's certificate,
/// `h3` ALPN and at least two negotiated paths.
pub struct MultipathNoqAcceptor {
    endpoint: h3_noq::noq::Endpoint,
    path_timeout: Duration,
}

impl MultipathNoqAcceptor {
    /// Wrap an already configured noq server endpoint.
    pub fn new(endpoint: h3_noq::noq::Endpoint) -> Self {
        Self {
            endpoint,
            path_timeout: Duration::from_secs(10),
        }
    }

    /// Set how long to wait for the first validated secondary path.
    #[must_use]
    pub fn with_path_timeout(mut self, timeout: Duration) -> Self {
        self.path_timeout = timeout;
        self
    }
}

impl H3Acceptor for MultipathNoqAcceptor {
    type CONN = h3_noq::Connection;
    type OS = h3_noq::OpenStreams;
    type SS = h3_noq::SendStream<Bytes>;
    type RS = h3_noq::RecvStream;
    type BS = h3_noq::BidiStream<Bytes>;

    async fn accept(&mut self) -> Result<Option<Self::CONN>, h3_util::Error> {
        while let Some(incoming) = self.endpoint.accept().await {
            let conn = match incoming.await {
                Ok(conn) => conn,
                Err(error) => {
                    // A single incompatible or malicious QUIC handshake must
                    // not take down the listener for all future clients.
                    tracing::warn!(%error, "HTTP/3 QUIC handshake rejected");
                    continue;
                }
            };
            if !conn.is_multipath_enabled() {
                conn.close(0u32.into(), b"multipath QUIC negotiation required");
                continue;
            }

            // Fail closed: admission requires observing a validated secondary
            // path, not merely a multipath-capable peer or local configuration.
            let mut events = conn.path_events();
            let validated = tokio::time::timeout(self.path_timeout, async {
                while let Some(event) = events.next().await {
                    if let Ok(h3_noq::noq::PathEvent::Established { id, .. }) = event
                        && id != h3_noq::noq::PathId::ZERO
                    {
                        return Some(id);
                    }
                }
                None
            })
            .await
            .ok()
            .flatten();

            let Some(secondary) = validated else {
                conn.close(0u32.into(), b"secondary QUIC path validation required");
                continue;
            };

            // A validated connection must not silently degrade to one path.
            let monitor_conn = conn.clone();
            tokio::spawn(async move {
                let mut primary_alive = true;
                let mut secondaries = HashSet::from([secondary]);
                while let Some(event) = events.next().await {
                    match event {
                        Ok(h3_noq::noq::PathEvent::Established { id, .. })
                            if id != h3_noq::noq::PathId::ZERO =>
                        {
                            secondaries.insert(id);
                        }
                        Ok(h3_noq::noq::PathEvent::Abandoned { id, .. }) => {
                            if id == h3_noq::noq::PathId::ZERO {
                                primary_alive = false;
                            } else {
                                secondaries.remove(&id);
                            }
                            if usize::from(primary_alive) + secondaries.len() < 2 {
                                monitor_conn.close(0u32.into(), b"multipath path count below two");
                                return;
                            }
                        }
                        Err(_) => {
                            monitor_conn.close(0u32.into(), b"multipath path events lost");
                            return;
                        }
                        _ => {}
                    }
                }
            });
            return Ok(Some(h3_noq::Connection::new(conn)));
        }
        Ok(None)
    }
}

/// Serves a Connect-Rust dispatcher over HTTP/3 without Hyper's TCP driver.
pub struct H3Server<A> {
    acceptor: A,
}

impl<A: H3Acceptor> H3Server<A> {
    /// Construct a server from an HTTP/3 acceptor.
    pub fn new(acceptor: A) -> Self {
        Self { acceptor }
    }

    /// Accept and serve HTTP/3 streams, dispatching to existing RPC handlers.
    ///
    /// Connection-level failures are logged and do not terminate the listener.
    /// No HTTP/1.1 or HTTP/2 socket is opened.
    pub async fn serve<D: Dispatcher>(
        mut self,
        service: ConnectRpcService<D>,
    ) -> Result<(), h3_util::Error> {
        while let Some(conn) = self.acceptor.accept().await? {
            let service = service.clone();
            tokio::spawn(async move {
                if let Err(error) = serve_connection::<A, D>(conn, service).await {
                    tracing::warn!(%error, "HTTP/3 connection terminated");
                }
            });
        }
        Ok(())
    }
}

async fn serve_connection<A: H3Acceptor, D: Dispatcher>(
    conn: A::CONN,
    service: ConnectRpcService<D>,
) -> Result<(), h3_util::Error> {
    let mut conn = h3::server::Connection::new(conn).await?;
    loop {
        let resolver = match conn.accept().await {
            Ok(Some(resolver)) => resolver,
            Ok(None) => return Ok(()),
            Err(error) if error.is_h3_no_error() => return Ok(()),
            Err(error) => return Err(error.into()),
        };
        let service = service.clone();
        tokio::spawn(async move {
            if let Err(error) = serve_request::<A, D>(resolver, service).await {
                tracing::warn!(%error, "HTTP/3 RPC request terminated");
            }
        });
    }
}

async fn serve_request<A: H3Acceptor, D: Dispatcher>(
    resolver: h3::server::RequestResolver<A::CONN, Bytes>,
    service: ConnectRpcService<D>,
) -> Result<(), h3_util::Error> {
    let (request, stream) = resolver.resolve_request().await?;
    let (parts, _) = request.into_parts();
    let (mut sender, receiver) = stream.split();

    let response = service
        .oneshot(Request::from_parts(parts, H3IncomingServer::new(receiver)))
        .await
        .map_err(|never| match never {})?;

    let (parts, body) = response.into_parts();
    sender
        .send_response(Response::from_parts(parts, ()))
        .await?;
    send_h3_server_body::<_, A::BS>(&mut sender, body).await?;
    Ok(())
}
