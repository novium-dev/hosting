use crate::config::TlsConfig;
use crate::utils::bad;
use anyhow::Context as _;
use core::pin::Pin;
use core::task::{Context, Poll};
use core::time::Duration;
use database_agent_common::types::DatabaseType;
use parking_lot::{Mutex, RwLock};
use rustls::ServerConfig;
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject as _;
use rustls::pki_types::{CertificateDer, PrivateKeyDer};
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use std::io::{self, IoSlice};
use std::sync::Arc;
use std::time::SystemTime;
use tokio::io::{AsyncRead, AsyncReadExt as _, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::server::TlsStream;

const RELOAD_INTERVAL: Duration = Duration::from_secs(300);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const SNIFF_LENGTH: usize = 3;
const TLS_HANDSHAKE_RECORD: u8 = 0x16;
const TLS_MAJOR_VERSION: u8 = 0x03;
const TLS_MAX_MINOR_VERSION: u8 = 0x04;
const POSTGRES_ALPN: &[u8] = b"postgresql";

#[derive(Debug)]
struct Resolver(RwLock<Arc<CertifiedKey>>);

impl ResolvesServerCert for Resolver {
    fn resolve(&self, _client_hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        Some(Arc::clone(&self.0.read()))
    }
}

pub struct Tls {
    config: TlsConfig,
    resolver: Arc<Resolver>,
    modified: Mutex<(SystemTime, SystemTime)>,
    plain: TlsAcceptor,
    postgres: TlsAcceptor,
}

impl Tls {
    pub async fn load(config: TlsConfig) -> anyhow::Result<Arc<Self>> {
        let modified = modified_times(&config).await?;
        let resolver = Arc::new(Resolver(RwLock::new(Arc::new(load_key(&config).await?))));

        let provider =
            Arc::clone(CryptoProvider::get_default().context("no crypto provider is installed")?);

        let acceptor = |alpn: &[&[u8]]| -> anyhow::Result<TlsAcceptor> {
            let mut server = ServerConfig::builder_with_provider(Arc::clone(&provider))
                .with_safe_default_protocol_versions()?
                .with_no_client_auth()
                .with_cert_resolver(Arc::clone(&resolver) as Arc<dyn ResolvesServerCert>);
            server.alpn_protocols = alpn.iter().map(|protocol| protocol.to_vec()).collect();
            Ok(TlsAcceptor::from(Arc::new(server)))
        };

        Ok(Arc::new(Self {
            plain: acceptor(&[])?,
            postgres: acceptor(&[POSTGRES_ALPN])?,
            resolver,
            modified: Mutex::new(modified),
            config,
        }))
    }

    pub const fn required(&self) -> bool {
        self.config.required
    }

    pub async fn accept(&self, stream: Sniffed, kind: DatabaseType) -> io::Result<ClientStream> {
        let acceptor = match kind {
            DatabaseType::Postgres => &self.postgres,
            DatabaseType::Mariadb | DatabaseType::Mongodb | DatabaseType::Redis => &self.plain,
        };

        let stream = tokio::time::timeout(HANDSHAKE_TIMEOUT, acceptor.accept(stream))
            .await
            .map_err(|_err| io::Error::new(io::ErrorKind::TimedOut, "tls handshake timed out"))??;

        Ok(ClientStream::Tls(Box::new(stream)))
    }

    pub fn spawn_reload(self: &Arc<Self>) {
        let tls = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(RELOAD_INTERVAL);
            interval.tick().await;
            loop {
                interval.tick().await;
                tls.reload_if_changed().await;
            }
        });
    }

    async fn reload_if_changed(&self) {
        let modified = match modified_times(&self.config).await {
            Ok(modified) => modified,
            Err(err) => {
                tracing::warn!("failed to check the tls certificate for changes: {err:?}");
                return;
            }
        };
        if *self.modified.lock() == modified {
            return;
        }

        match load_key(&self.config).await {
            Ok(key) => {
                *self.resolver.0.write() = Arc::new(key);
                *self.modified.lock() = modified;
                tracing::info!("reloaded the tls certificate");
            }
            Err(err) => tracing::warn!("failed to reload the tls certificate: {err:?}"),
        }
    }
}

async fn modified_times(config: &TlsConfig) -> anyhow::Result<(SystemTime, SystemTime)> {
    let modified = async |path: &std::path::Path| {
        tokio::fs::metadata(path)
            .await
            .and_then(|metadata| metadata.modified())
            .with_context(|| format!("failed to stat {}", path.display()))
    };

    Ok((modified(&config.cert).await?, modified(&config.key).await?))
}

async fn load_key(config: &TlsConfig) -> anyhow::Result<CertifiedKey> {
    let cert = tokio::fs::read(&config.cert)
        .await
        .with_context(|| format!("failed to read {}", config.cert.display()))?;
    let key = tokio::fs::read(&config.key)
        .await
        .with_context(|| format!("failed to read {}", config.key.display()))?;

    let chain = CertificateDer::pem_slice_iter(&cert)
        .collect::<Result<Vec<_>, _>>()
        .with_context(|| format!("failed to parse {}", config.cert.display()))?;
    anyhow::ensure!(
        !chain.is_empty(),
        "{} holds no certificate",
        config.cert.display()
    );
    let key = PrivateKeyDer::from_pem_slice(&key)
        .with_context(|| format!("failed to parse {}", config.key.display()))?;

    let provider = CryptoProvider::get_default().context("no crypto provider is installed")?;
    CertifiedKey::from_der(chain, key, provider)
        .context("the tls certificate does not match its key")
}

pub async fn open(
    tls: Option<&Tls>,
    tcp: TcpStream,
    kind: DatabaseType,
) -> io::Result<ClientStream> {
    let (stream, hello) = Sniffed::sniff(tcp).await?;
    match tls {
        Some(tls) if hello => tls.accept(stream, kind).await,
        _ => Ok(ClientStream::Plain(stream)),
    }
}

pub struct Sniffed {
    prefix: Vec<u8>,
    offset: usize,
    inner: TcpStream,
}

impl Sniffed {
    pub const fn new(inner: TcpStream) -> Self {
        Self {
            prefix: Vec::new(),
            offset: 0,
            inner,
        }
    }

    async fn sniff(mut inner: TcpStream) -> io::Result<(Self, bool)> {
        let mut prefix = vec![0; SNIFF_LENGTH];
        inner.read_exact(&mut prefix).await?;

        let hello = matches!(
            *prefix,
            [TLS_HANDSHAKE_RECORD, TLS_MAJOR_VERSION, minor, ..] if minor <= TLS_MAX_MINOR_VERSION
        );

        Ok((
            Self {
                prefix,
                offset: 0,
                inner,
            },
            hello,
        ))
    }
}

impl AsyncRead for Sniffed {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let this = self.get_mut();
        if let Some(rest) = this
            .prefix
            .get(this.offset..)
            .filter(|rest| !rest.is_empty())
        {
            let count = rest.len().min(buffer.remaining());
            buffer.put_slice(rest.get(..count).unwrap_or_default());
            this.offset = this.offset.saturating_add(count);
            return Poll::Ready(Ok(()));
        }

        Pin::new(&mut this.inner).poll_read(context, buffer)
    }
}

impl AsyncWrite for Sniffed {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write(context, buffer)
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffers: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.get_mut().inner).poll_write_vectored(context, buffers)
    }

    fn is_write_vectored(&self) -> bool {
        self.inner.is_write_vectored()
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_flush(context)
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().inner).poll_shutdown(context)
    }
}

pub enum ClientStream {
    Plain(Sniffed),
    Tls(Box<TlsStream<Sniffed>>),
}

impl ClientStream {
    pub const fn is_tls(&self) -> bool {
        matches!(*self, Self::Tls(_))
    }

    pub async fn upgrade(self, tls: &Tls, kind: DatabaseType) -> io::Result<Self> {
        match self {
            Self::Plain(stream) => tls.accept(stream, kind).await,
            Self::Tls(_) => Err(bad("the connection is already encrypted")),
        }
    }
}

impl AsyncRead for ClientStream {
    fn poll_read(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(context, buffer),
            Self::Tls(stream) => Pin::new(stream).poll_read(context, buffer),
        }
    }
}

impl AsyncWrite for ClientStream {
    fn poll_write(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffer: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(context, buffer),
            Self::Tls(stream) => Pin::new(stream).poll_write(context, buffer),
        }
    }

    fn poll_write_vectored(
        self: Pin<&mut Self>,
        context: &mut Context<'_>,
        buffers: &[IoSlice<'_>],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write_vectored(context, buffers),
            Self::Tls(stream) => Pin::new(stream).poll_write_vectored(context, buffers),
        }
    }

    fn is_write_vectored(&self) -> bool {
        match *self {
            Self::Plain(ref stream) => stream.is_write_vectored(),
            Self::Tls(ref stream) => stream.is_write_vectored(),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(context),
            Self::Tls(stream) => Pin::new(stream).poll_flush(context),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(context),
            Self::Tls(stream) => Pin::new(stream).poll_shutdown(context),
        }
    }
}
