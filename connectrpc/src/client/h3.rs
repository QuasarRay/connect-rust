//! Native multipath HTTP/3 client backed by the existing h3-noq transport.
//!
//! The RPC layer remains independent of QUIC. The connector admits a connection
//! only after noq negotiates multipath and validates a secondary network path.

use std::{collections::HashSet, io, net::SocketAddr, sync::Arc, time::Duration};

use bytes::Bytes;
use futures::StreamExt;
use h3_util::client::{H3Channel, H3Connector};
use http::{Request, Response, Uri};
use tower::ServiceExt;

use super::{BoxFuture, ClientBody, ClientTransport};
use crate::ConnectError;

/// Noq-backed connector that requires a validated non-primary QUIC path.
#[derive(Clone)]
pub struct MultipathNoqConnector {
    endpoint: h3_noq::noq::Endpoint,
    remote: SocketAddr,
    server_name: Arc<str>,
    secondary_paths: Arc<[h3_noq::noq::FourTuple]>,
    path_timeout: Duration,
}

impl MultipathNoqConnector {
    /// Configure an existing TLS-authenticated noq endpoint.
    ///
    /// The caller must configure HTTP/3-only ALPN (`h3`) and advertise at
    /// least two multipath paths on both sides before connecting.
    ///
    /// At least one secondary path must be provided. The remote address and
    /// source IP combinations must actually be routable by the endpoint.
    pub fn new(
        endpoint: h3_noq::noq::Endpoint,
        remote: SocketAddr,
        server_name: impl Into<Arc<str>>,
        secondary_paths: impl Into<Arc<[h3_noq::noq::FourTuple]>>,
    ) -> Result<Self, ConnectError> {
        let secondary_paths = secondary_paths.into();
        if secondary_paths.is_empty() {
            return Err(ConnectError::invalid_argument(
                "multipath HTTP/3 requires at least one secondary network path",
            ));
        }
        Ok(Self {
            endpoint,
            remote,
            server_name: server_name.into(),
            secondary_paths,
            path_timeout: Duration::from_secs(10),
        })
    }

    /// Bound the time spent validating each additional path.
    #[must_use]
    pub fn with_path_timeout(mut self, timeout: Duration) -> Self {
        self.path_timeout = timeout;
        self
    }
}

impl H3Connector for MultipathNoqConnector {
    type CONN = h3_noq::Connection;
    type OS = h3_noq::OpenStreams;
    type SS = h3_noq::SendStream<Bytes>;
    type RS = h3_noq::RecvStream;
    type BS = h3_noq::BidiStream<Bytes>;

    async fn connect(&self) -> Result<Self::CONN, h3_util::Error> {
        let conn = self
            .endpoint
            .connect(self.remote, &self.server_name)?
            .await?;
        if !conn.is_multipath_enabled() {
            return Err(io::Error::other("peer did not negotiate multipath QUIC").into());
        }

        // Subscribe before opening paths so abandonment cannot be missed
        // between path validation and enabling the HTTP/3 request sender.
        let mut events = conn.path_events();
        let mut secondaries = HashSet::new();
        for path in self.secondary_paths.iter() {
            // The handshake can complete before PATH_NEW_CONNECTION_ID arrives.
            // noq reports this temporary lack of path credits as
            // RemoteCidsExhausted (or MaxPathIdReached), so wait for credit
            // without bypassing admission or retrying permanent failures.
            let opened = tokio::time::timeout(self.path_timeout, async {
                loop {
                    match conn
                        .open_path_ensure(*path, h3_noq::noq::PathStatus::Available)
                        .await
                    {
                        Ok(opened) => break Ok(opened),
                        Err(
                            h3_noq::noq::PathError::RemoteCidsExhausted
                            | h3_noq::noq::PathError::MaxPathIdReached,
                        ) => tokio::time::sleep(Duration::from_millis(100)).await,
                        Err(err) => break Err(err),
                    }
                }
            })
            .await??;
            if opened.id() != h3_noq::noq::PathId::ZERO {
                secondaries.insert(opened.id());
            }
        }
        if secondaries.is_empty() {
            return Err(io::Error::other("no distinct secondary QUIC path was validated").into());
        }

        // Reconnecting is delegated to h3-util. Closing the QUIC connection
        // here prevents its driver from silently using a sole remaining path.
        let monitor_conn = conn.clone();
        tokio::spawn(async move {
            let mut primary_alive = true;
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

        Ok(h3_noq::Connection::new(conn))
    }
}

/// A cloneable HTTP/3-only transport for generated Connect-Rust clients.
///
/// This retains the existing `ClientTransport` contract and delegates HTTP/3
/// stream processing, trailers, and reconnection to tonic-h3's `h3-util`.
#[derive(Clone)]
pub struct H3Client {
    channel: Arc<tokio::sync::Mutex<H3Channel<MultipathNoqConnector, ClientBody>>>,
}

impl H3Client {
    /// Construct a client for an authenticated HTTPS origin.
    pub fn new(connector: MultipathNoqConnector, origin: Uri) -> Result<Self, ConnectError> {
        if origin.scheme_str() != Some("https") {
            return Err(ConnectError::invalid_argument(
                "multipath HTTP/3 requires an https:// origin",
            ));
        }
        Ok(Self {
            channel: Arc::new(tokio::sync::Mutex::new(H3Channel::new(
                connector, origin, None,
            ))),
        })
    }
}

impl std::fmt::Debug for H3Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("H3Client").finish_non_exhaustive()
    }
}

impl ClientTransport for H3Client {
    type ResponseBody = h3_util::client_body::H3IncomingClient<h3_noq::RecvStream, Bytes>;
    type Error = ConnectError;

    fn send(
        &self,
        request: Request<ClientBody>,
    ) -> BoxFuture<'static, Result<Response<Self::ResponseBody>, Self::Error>> {
        let channel = Arc::clone(&self.channel);
        Box::pin(async move {
            let service = channel.lock().await.clone();
            service.oneshot(request).await.map_err(|error| {
                ConnectError::unavailable_from_transport(
                    "multipath HTTP/3 request failed",
                    io::Error::other(error),
                )
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ErrorCode;

    #[tokio::test]
    async fn rejects_empty_secondary_path_configuration() {
        let endpoint = h3_noq::noq::Endpoint::client("127.0.0.1:0".parse().expect("bind address"))
            .expect("client endpoint");
        let remote: SocketAddr = "127.0.0.1:4433".parse().expect("remote address");
        let result = MultipathNoqConnector::new(
            endpoint,
            remote,
            "localhost",
            Vec::<h3_noq::noq::FourTuple>::new(),
        );
        let error = result
            .err()
            .expect("empty secondary paths must be rejected");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }

    #[tokio::test]
    async fn rejects_plaintext_http_origin() {
        let endpoint = h3_noq::noq::Endpoint::client("127.0.0.1:0".parse().expect("bind address"))
            .expect("client endpoint");
        let remote: SocketAddr = "127.0.0.1:4433".parse().expect("remote address");
        let connector = MultipathNoqConnector::new(
            endpoint,
            remote,
            "localhost",
            vec![h3_noq::noq::FourTuple::from(remote)],
        )
        .expect("connector configuration");
        let uri: Uri = "http://localhost:4433".parse().expect("HTTP URI");
        let error = H3Client::new(connector, uri).expect_err("plaintext HTTP must be rejected");
        assert_eq!(error.code, ErrorCode::InvalidArgument);
    }
}
