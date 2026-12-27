//! A loopback HTTPS provider. Each accepted request waits for the test to
//! supply a response or drop the connection, so tests need no timing sleeps.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    task::JoinHandle,
};
use tokio_rustls::{
    TlsAcceptor,
    rustls::{
        ServerConfig,
        crypto::ring,
        pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject},
    },
    server::TlsStream,
};

pub struct Provider {
    pub origin: String,
    count: Arc<AtomicUsize>,
    incoming: mpsc::UnboundedReceiver<Exchange>,
    listener: JoinHandle<()>,
}

pub struct Exchange {
    pub request: String,
    stream: TlsStream<TcpStream>,
}

impl Provider {
    pub async fn start() -> Self {
        Self::with_identity(
            include_bytes!("postgres-tls/server.pem"),
            include_bytes!("postgres-tls/server.key"),
        )
        .await
    }

    #[allow(dead_code)]
    pub async fn inference() -> Self {
        Self::with_identity(
            include_bytes!("inference-tls/server.pem"),
            include_bytes!("inference-tls/server.key"),
        )
        .await
    }
    async fn with_identity(cert: &[u8], key: &[u8]) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!(
            "https://localhost:{}",
            listener.local_addr().unwrap().port()
        );
        let cert = CertificateDer::from_pem_slice(cert).unwrap();
        let key = PrivateKeyDer::from_pem_slice(key).unwrap();
        let config = ServerConfig::builder_with_provider(ring::default_provider().into())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(vec![cert], key)
            .unwrap();
        let tls = TlsAcceptor::from(Arc::new(config));
        let (tx, incoming) = mpsc::unbounded_channel();
        let count = Arc::new(AtomicUsize::new(0));
        let accepted = count.clone();
        let listener = tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                // Failed certificate or hostname checks must never reach HTTP.
                if let Ok(stream) = tls.accept(socket).await
                    && let Ok(exchange) = Exchange::read(stream).await
                {
                    accepted.fetch_add(1, Ordering::SeqCst);
                    if tx.send(exchange).is_err() {
                        break;
                    }
                }
            }
        });
        Self {
            origin,
            count,
            incoming,
            listener,
        }
    }

    pub fn count(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    pub async fn next(&mut self) -> Exchange {
        tokio::time::timeout(std::time::Duration::from_secs(15), self.incoming.recv())
            .await
            .expect("timed out waiting for HTTPS request")
            .unwrap()
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        self.listener.abort();
    }
}

impl Exchange {
    async fn read(stream: TlsStream<TcpStream>) -> std::io::Result<Self> {
        let mut reader = BufReader::new(stream);
        let mut request = String::new();
        while !request.ends_with("\r\n\r\n") {
            if reader.read_line(&mut request).await? == 0 {
                return Err(std::io::ErrorKind::UnexpectedEof.into());
            }
        }
        let length = request
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(key, _)| key.eq_ignore_ascii_case("content-length"))
            .map_or(0, |(_, value)| value.trim().parse().unwrap());
        let mut body = vec![0; length];
        reader.read_exact(&mut body).await?;
        request.push_str(std::str::from_utf8(&body).unwrap());
        Ok(Self {
            request,
            stream: reader.into_inner(),
        })
    }

    pub async fn write(&mut self, response: &[u8]) {
        self.stream.write_all(response).await.unwrap();
        self.stream.flush().await.unwrap();
    }

    pub async fn json(mut self, status: u16, body: &str) {
        self.write(format!("HTTP/1.1 {status} Reply\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
    }
}
