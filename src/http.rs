use std::{
    fmt,
    fs::File,
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use polling::{Event, Events, Poller};
use rustls::{
    CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    crypto::{CryptoProvider, aws_lc_rs, verify_tls12_signature, verify_tls13_signature},
    pki_types::{CertificateDer, ServerName, UnixTime, pem::PemObject},
};
use rustls_platform_verifier::Verifier;
use url::{Position, Url};

use crate::{
    address::host_of,
    model::{BodyView, Redirect, Res, Sent, Stage, Timing, is_token},
    prepare::{Payload, Prepared, login_of},
};

pub const DISPLAY_LIMIT_BYTES: usize = 5 * 1024 * 1024;
const MAX_REDIRECTS: usize = 10;
const PREVIEW_BYTES: usize = 100_000;
const MAX_HEAD_BYTES: usize = 1024 * 1024;
/// How often a waiting request checks whether it was cancelled.
const CHECK: Duration = Duration::from_millis(50);
/// How long one address has to connect before the next is tried as well.
const NEXT_ADDRESS: Duration = Duration::from_millis(250);

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Relaxed);
    }
    fn is_set(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }
}

pub struct Options {
    /// Zero means no limit.
    pub timeout_seconds: f64,
    pub follow_redirects: bool,
    pub proxy: String,
    pub no_proxy: String,
    pub ca_file: String,
    pub insecure_hosts: Vec<String>,
    pub cancel: Cancel,
    /// Where the whole response body is written.
    pub body_file: PathBuf,
}

pub struct HttpResponse {
    pub status: u16,
    pub status_text: String,
    pub headers: Vec<(String, String)>,
    pub redirects: Vec<Redirect>,
    pub timing: Timing,
    pub body_bytes: u64,
    pub sent: Sent,
}

/// Says which stage broke when no complete response arrived.
#[derive(Debug)]
pub struct HttpFailure {
    pub stage: Stage,
    pub code: String,
    pub message: String,
    pub host: String,
    pub sent: Sent,
}

/// A failure that TriCurlAtops words itself. It travels inside an io::Error.
#[derive(Debug)]
struct Fault(&'static str, String);

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.1)
    }
}
impl std::error::Error for Fault {}

fn fault(code: &'static str, message: impl Into<String>) -> io::Error {
    io::Error::other(Fault(code, message.into()))
}

fn describe(error: &io::Error, host: &str) -> (String, String) {
    let inner = error.get_ref();
    if let Some(Fault(code, message)) = inner.and_then(|e| e.downcast_ref()) {
        return ((*code).into(), message.clone());
    }
    if let Some(error) = inner.and_then(|e| e.downcast_ref::<rustls::Error>()) {
        use CertificateError as C;
        let rustls::Error::InvalidCertificate(reason) = error else { return ("TLS_ERROR".into(), format!("{error}.")) };
        let (code, message) = match reason {
            C::UnknownIssuer => ("CERT_UNKNOWN_ISSUER", "It was issued by an authority that this computer does not trust.".into()),
            C::Expired | C::ExpiredContext { .. } => ("CERT_EXPIRED", "The certificate has expired.".into()),
            C::NotValidYet | C::NotValidYetContext { .. } => ("CERT_NOT_YET_VALID", "The certificate is not valid yet.".into()),
            C::NotValidForName | C::NotValidForNameContext { .. } => ("CERT_WRONG_HOST", format!("The certificate is not for {host}.")),
            C::Revoked => ("CERT_REVOKED", "The certificate was revoked by its issuer.".into()),
            _ => ("CERT_INVALID", format!("{error}.")),
        };
        return (code.into(), message);
    }
    use io::ErrorKind as K;
    let code = match error.kind() {
        K::ConnectionRefused => "ECONNREFUSED",
        K::ConnectionReset => "ECONNRESET",
        K::ConnectionAborted => "ECONNABORTED",
        K::TimedOut => "ETIMEDOUT",
        K::HostUnreachable | K::NetworkUnreachable => "UNREACHABLE",
        K::UnexpectedEof => "CLOSED_EARLY",
        _ => "IO_ERROR",
    };
    let message = error.to_string();
    (code.into(), message.split(" (os error").next().unwrap_or_default().trim().to_owned())
}

/// Checks a host against a list such as "localhost,.example.com,10.0.0.1:8080".
pub fn bypasses_proxy(url: &Url, no_proxy: &str) -> bool {
    let host = url.host_str().unwrap_or_default().to_lowercase();
    no_proxy.to_lowercase().split(|c: char| c.is_whitespace() || c == ',').filter(|entry| !entry.is_empty()).any(|entry| {
        let name = entry.trim_start_matches('*').trim_start_matches('.');
        entry == "*" || entry == host_of(url) || host == name || (!name.is_empty() && host.ends_with(&format!(".{name}")))
    })
}

#[derive(Clone)]
struct Limits {
    cancel: Cancel,
    deadline: Option<Instant>,
    seconds: f64,
}

impl Limits {
    /// Fails once the request is cancelled or out of time. Otherwise says how long to wait before checking again.
    fn check(&self) -> io::Result<Duration> {
        if self.cancel.is_set() {
            return Err(fault("CANCELLED", "The request was cancelled."));
        }
        let Some(deadline) = self.deadline else { return Ok(CHECK) };
        match deadline.checked_duration_since(Instant::now()) {
            Some(left) => Ok(left.clamp(Duration::from_millis(1), CHECK)),
            None => Err(fault("TIMEOUT", format!("No response arrived within {} seconds.", self.seconds))),
        }
    }

    /// Waits for a worker thread, while still noticing a cancel or the deadline.
    fn receive<T>(&self, from: &mpsc::Receiver<T>) -> io::Result<T> {
        loop {
            match from.recv_timeout(self.check()?) {
                Ok(value) => return Ok(value),
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(io::Error::other("The worker stopped.")),
            }
        }
    }
}

fn find_host(host: &str, port: u16, limits: &Limits) -> io::Result<Vec<SocketAddr>> {
    let host = host.trim_matches(['[', ']']).to_owned();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(vec![(ip, port).into()]);
    }
    let (send, receive) = mpsc::channel();
    let name = host.clone();
    thread::spawn(move || send.send((name.as_str(), port).to_socket_addrs().map(Vec::from_iter)));
    let addresses = limits.receive(&receive)?.map_err(|_| fault("HOST_NOT_FOUND", format!("{host} has no address.")))?;
    if addresses.is_empty() { Err(fault("HOST_NOT_FOUND", format!("{host} has no address."))) } else { Ok(addresses) }
}

/// Windows retries a refused connection for two seconds.
/// That only wastes time when the refusal comes from this computer.
#[cfg(windows)]
fn refuse_quickly(socket: &socket2::Socket) {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::WSAIoctl;
    #[repr(C)]
    struct InitialRto {
        rtt: u16,
        max_syn_retransmissions: u8,
    }
    const SIO_TCP_INITIAL_RTO: u32 = 0x9800_0011;
    const NO_SYN_RETRANSMISSIONS: u8 = 0xfe;
    let input = InitialRto { rtt: NO_SYN_RETRANSMISSIONS.into(), max_syn_retransmissions: NO_SYN_RETRANSMISSIONS };
    let mut returned = 0;
    // SAFETY: the input buffer is a live value of the size given, and the call is synchronous.
    unsafe {
        WSAIoctl(
            socket.as_raw_socket() as _,
            SIO_TCP_INITIAL_RTO,
            (&raw const input).cast(),
            size_of::<InitialRto>() as u32,
            std::ptr::null_mut(),
            0,
            &mut returned,
            std::ptr::null_mut(),
            None,
        );
    }
}
#[cfg(not(windows))]
fn refuse_quickly(_: &socket2::Socket) {}

fn open_socket(address: SocketAddr) -> io::Result<TcpStream> {
    let socket = socket2::Socket::new(socket2::Domain::for_address(address), socket2::Type::STREAM, None)?;
    if address.ip().is_loopback() {
        refuse_quickly(&socket);
    }
    socket.connect(&address.into())?;
    Ok(socket.into())
}

/// Connects to whichever address answers first, starting them a moment apart.
fn connect(addresses: Vec<SocketAddr>, limits: &Limits) -> io::Result<TcpStream> {
    let (send, receive) = mpsc::channel();
    let mut waiting = addresses.into_iter().peekable();
    let mut running = 0;
    let mut first_error = None;
    let mut next_at = Instant::now();
    loop {
        if Instant::now() >= next_at
            && let Some(address) = waiting.next()
        {
            let send = send.clone();
            thread::spawn(move || send.send(open_socket(address)));
            running += 1;
            next_at = Instant::now() + NEXT_ADDRESS;
        }
        match receive.recv_timeout(limits.check()?) {
            Ok(Ok(stream)) => return Ok(stream),
            Ok(Err(error)) => {
                running -= 1;
                let first = first_error.get_or_insert(error);
                if running == 0 && waiting.peek().is_none() {
                    return Err(std::mem::replace(first, io::ErrorKind::Other.into()));
                }
                next_at = Instant::now();
            }
            Err(_) => {}
        }
    }
}

/// A connection whose waits can be cancelled.
struct Socket {
    stream: TcpStream,
    poller: Poller,
    limits: Limits,
}

impl Socket {
    fn new(stream: TcpStream, limits: Limits) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        stream.set_nodelay(true)?;
        let poller = Poller::new()?;
        // SAFETY: Drop removes the stream from the poller before either is closed.
        unsafe { poller.add(&stream, Event::none(0))? };
        Ok(Self { stream, poller, limits })
    }

    fn wait(&self, interest: Event) -> io::Result<Event> {
        let mut events = Events::new();
        loop {
            let slice = self.limits.check()?;
            self.poller.modify(&self.stream, interest)?;
            events.clear();
            self.poller.wait(&mut events, Some(slice))?;
            if let Some(event) = events.iter().next() {
                return Ok(event);
            }
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = self.poller.delete(&self.stream);
    }
}

fn would_block<T>(result: &io::Result<T>) -> bool {
    result.as_ref().is_err_and(|e| e.kind() == io::ErrorKind::WouldBlock)
}

impl Read for Socket {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        loop {
            self.limits.check()?;
            let result = self.stream.read(buffer);
            if !would_block(&result) {
                return result;
            }
            self.wait(Event::readable(0))?;
        }
    }
}

impl Write for Socket {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        loop {
            self.limits.check()?;
            let result = self.stream.write(buffer);
            if !would_block(&result) {
                return result;
            }
            self.wait(Event::writable(0))?;
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

enum Connection {
    Plain(Socket),
    Tls(Box<ClientConnection>, Socket),
}

impl Connection {
    fn limits(&mut self) -> &mut Limits {
        match self {
            Self::Plain(socket) | Self::Tls(_, socket) => &mut socket.limits,
        }
    }

    /// Sends all the data, or returns false when the server started to answer first.
    /// A server may refuse an upload without reading it, and then waiting to write would never end.
    fn send(&mut self, mut data: &[u8]) -> io::Result<bool> {
        let closed = || io::Error::from(io::ErrorKind::ConnectionReset);
        match self {
            Self::Plain(socket) => {
                while !data.is_empty() {
                    let result = socket.stream.write(data);
                    if !would_block(&result) {
                        data = &data[result?..];
                    } else if socket.wait(Event::all(0))?.readable {
                        let peeked = socket.stream.peek(&mut [0]);
                        if !would_block(&peeked) {
                            return if peeked? == 0 { Err(closed()) } else { Ok(false) };
                        }
                    }
                }
            }
            Self::Tls(tls, socket) => {
                while !data.is_empty() || tls.wants_write() {
                    data = &data[tls.writer().write(data)?..];
                    let result = tls.write_tls(&mut socket.stream);
                    if !would_block(&result) {
                        result?;
                    } else if socket.wait(Event::all(0))?.readable {
                        let read = tls.read_tls(&mut socket.stream);
                        if !would_block(&read) {
                            if read? == 0 {
                                return Err(closed());
                            }
                            // Session tickets also arrive here, and they are not an answer.
                            let state = tls.process_new_packets().map_err(io::Error::other)?;
                            if state.plaintext_bytes_to_read() > 0 {
                                return Ok(false);
                            }
                        }
                    }
                }
            }
        }
        Ok(true)
    }
}

impl Read for Connection {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Plain(socket) => socket.read(buffer),
            Self::Tls(tls, socket) => rustls::Stream::new(&mut **tls, socket).read(buffer),
        }
    }
}

/// Accepts any certificate. It is used only for hosts the user has chosen to trust.
#[derive(Debug)]
struct AcceptAny(Arc<CryptoProvider>);

impl ServerCertVerifier for AcceptAny {
    fn verify_server_cert(
        &self,
        _: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls12_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        verify_tls13_signature(message, cert, dss, &self.0.signature_verification_algorithms)
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.0.signature_verification_algorithms.supported_schemes()
    }
}

/// Reads one or more certificates from a PEM file, or a single one from a DER file.
fn read_certificates(file: &str) -> io::Result<Vec<CertificateDer<'static>>> {
    let bad = |reason: String| fault("BAD_CA_FILE", format!("The CA certificate {file} could not be used. {reason}"));
    let bytes = std::fs::read(file).map_err(|e| bad(e.to_string()))?;
    let pem: Vec<_> = CertificateDer::pem_slice_iter(&bytes).collect::<Result<_, _>>().map_err(|e| bad(e.to_string()))?;
    Ok(if pem.is_empty() { vec![CertificateDer::from(bytes)] } else { pem })
}

fn tls_config(url: &Url, options: &Options) -> io::Result<ClientConfig> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let builder = ClientConfig::builder_with_provider(provider.clone()).with_safe_default_protocol_versions().map_err(io::Error::other)?;
    let verifier: Arc<dyn ServerCertVerifier> = if options.insecure_hosts.contains(&host_of(url)) {
        Arc::new(AcceptAny(provider))
    } else if options.ca_file.is_empty() {
        Arc::new(Verifier::new(provider).map_err(io::Error::other)?)
    } else {
        Arc::new(Verifier::new_with_extra_roots(read_certificates(&options.ca_file)?, provider).map_err(io::Error::other)?)
    };
    let mut config = builder.dangerous().with_custom_certificate_verifier(verifier).with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

struct Head {
    status: u16,
    reason: String,
    headers: Vec<(String, String)>,
    /// Bytes of the body that arrived together with the head.
    rest: Vec<u8>,
}

impl Head {
    fn get(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).map(|(_, value)| value.as_str())
    }
}

fn header_text(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(text) => text.into(),
        Err(_) => bytes.iter().map(|b| char::from(*b)).collect(),
    }
}

/// Reads the status line and headers, skipping interim replies such as 100 Continue.
fn read_head(from: &mut impl Read) -> io::Result<Head> {
    let mut data = vec![];
    let mut chunk = [0; 16 * 1024];
    loop {
        let mut slots = vec![httparse::EMPTY_HEADER; 512];
        let mut parsed = httparse::Response::new(&mut slots);
        match parsed.parse(&data) {
            Ok(httparse::Status::Complete(end)) => {
                let status = parsed.code.unwrap_or_default();
                let interim = (100..200).contains(&status) && status != 101;
                if !interim {
                    let headers = parsed.headers.iter().map(|h| (h.name.to_owned(), header_text(h.value))).collect();
                    let reason = parsed.reason.unwrap_or_default().to_owned();
                    return Ok(Head { status, reason, headers, rest: data.split_off(end) });
                }
                data.drain(..end);
                continue;
            }
            Ok(httparse::Status::Partial) if data.len() < MAX_HEAD_BYTES => {}
            Ok(_) => return Err(fault("BAD_RESPONSE", "The response headers are too long.")),
            Err(error) => return Err(fault("BAD_RESPONSE", format!("The reply was not valid HTTP. {error}."))),
        }
        match from.read(&mut chunk) {
            Ok(0) => return Err(fault("EMPTY_REPLY", "The server closed the connection without a full reply.")),
            Ok(count) => data.extend_from_slice(&chunk[..count]),
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => {
                return Err(fault("EMPTY_REPLY", "The server closed the connection without a full reply."));
            }
            Err(error) => return Err(error),
        }
    }
}

enum Framing {
    Length(u64),
    /// The bytes left in the current chunk. None before the first chunk.
    Chunked(Option<u64>),
    UntilClose,
}

/// The body of a response, without the framing that marks where it ends.
struct Incoming<R> {
    from: R,
    buffer: Vec<u8>,
    at: usize,
    framing: Framing,
}

impl<R: Read> Incoming<R> {
    fn new(from: R, head: &mut Head, bodyless: bool) -> io::Result<Self> {
        let framing = if bodyless {
            Framing::Length(0)
        } else if head.get("transfer-encoding").is_some_and(|v| v.to_lowercase().contains("chunked")) {
            Framing::Chunked(None)
        } else if let Some(length) = head.get("content-length") {
            let length = length.split(',').next().unwrap_or_default().trim();
            Framing::Length(length.parse().map_err(|_| fault("BAD_RESPONSE", format!("Content-Length is \"{length}\".")))?)
        } else {
            Framing::UntilClose
        };
        Ok(Self { from, buffer: std::mem::take(&mut head.rest), at: 0, framing })
    }

    /// Makes sure there is something in the buffer. Returns false at the end of the connection.
    fn fill(&mut self) -> io::Result<bool> {
        if self.at < self.buffer.len() {
            return Ok(true);
        }
        self.at = 0;
        self.buffer.resize(64 * 1024, 0);
        let count = match self.from.read(&mut self.buffer) {
            // Many servers close a TLS connection without saying so first.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => 0,
            result => result?,
        };
        self.buffer.truncate(count);
        Ok(count > 0)
    }

    fn take(&mut self, out: &mut [u8], limit: u64) -> io::Result<usize> {
        if !self.fill()? {
            return Ok(0);
        }
        let ready = &self.buffer[self.at..];
        let count = ready.len().min(out.len()).min(usize::try_from(limit).unwrap_or(usize::MAX));
        out[..count].copy_from_slice(&ready[..count]);
        self.at += count;
        Ok(count)
    }

    fn line(&mut self) -> io::Result<String> {
        let mut line = vec![];
        while line.len() < 8 * 1024 {
            if !self.fill()? {
                return Err(cut_short());
            }
            let byte = self.buffer[self.at];
            self.at += 1;
            if byte == b'\n' {
                return Ok(String::from_utf8_lossy(&line).trim().to_owned());
            }
            line.push(byte);
        }
        Err(fault("BAD_RESPONSE", "A chunk of the response has no valid size."))
    }
}

fn cut_short() -> io::Error {
    fault("CLOSED_EARLY", "The connection closed before the whole response arrived.")
}

impl<R: Read> Read for Incoming<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }
        match self.framing {
            Framing::UntilClose => self.take(out, u64::MAX),
            Framing::Length(0) => Ok(0),
            Framing::Length(left) => {
                let count = self.take(out, left)?;
                self.framing = Framing::Length(left - count as u64);
                if count == 0 { Err(cut_short()) } else { Ok(count) }
            }
            Framing::Chunked(left) => {
                let mut left = left.unwrap_or(0);
                if left == 0 {
                    let line = self.line()?;
                    let size = line.split(';').next().unwrap_or_default().trim();
                    left =
                        u64::from_str_radix(size, 16).map_err(|_| fault("BAD_RESPONSE", "A chunk of the response has no valid size."))?;
                    if left == 0 {
                        // Trailers may follow the last chunk. A server that closes here has still sent everything.
                        while self.line().is_ok_and(|line| !line.is_empty()) {}
                        self.framing = Framing::Length(0);
                        return Ok(0);
                    }
                }
                let count = self.take(out, left)?;
                if count == 0 {
                    return Err(cut_short());
                }
                left -= count as u64;
                if left == 0 {
                    self.line()?;
                }
                self.framing = Framing::Chunked(Some(left));
                Ok(count)
            }
        }
    }
}

/// Undoes each Content-Encoding, last one first. Encodings that TriCurlAtops does not know are left as they are.
fn decoded<'a>(mut body: Box<dyn Read + 'a>, encodings: &str) -> io::Result<Box<dyn Read + 'a>> {
    for encoding in encodings.split(',').rev() {
        let mut start = [0; 2];
        let mut have = 0;
        while have < 2 {
            match body.read(&mut start[have..])? {
                0 => break,
                count => have += count,
            }
        }
        // An empty body is often labelled as compressed, and the decoders would refuse it.
        if have == 0 {
            return Ok(body);
        }
        let whole = io::Cursor::new(start[..have].to_vec()).chain(body);
        body = match encoding.trim().to_lowercase().as_str() {
            "gzip" | "x-gzip" => Box::new(flate2::read::MultiGzDecoder::new(whole)),
            // Some servers send deflate without the zlib header that the standard asks for.
            "deflate" if start[0] & 0x0f == 8 && u16::from_be_bytes(start) % 31 == 0 => Box::new(flate2::read::ZlibDecoder::new(whole)),
            "deflate" => Box::new(flate2::read::DeflateDecoder::new(whole)),
            "br" => Box::new(brotli::Decompressor::new(whole, 16 * 1024)),
            "zstd" => Box::new(zstd::Decoder::new(whole)?),
            _ => Box::new(whole),
        };
    }
    Ok(body)
}

struct Marks {
    start: Instant,
    dns: Instant,
    connect: Instant,
    tls: Instant,
    headers: Instant,
}

fn proxy_for(url: &Url, options: &Options) -> io::Result<Option<Url>> {
    let proxy = options.proxy.trim();
    if proxy.is_empty() || bypasses_proxy(url, &options.no_proxy) {
        return Ok(None);
    }
    let full = if proxy.contains("://") { proxy.to_owned() } else { format!("http://{proxy}") };
    match Url::parse(&full) {
        Ok(url) if url.scheme() == "http" && url.host().is_some() => Ok(Some(url)),
        _ => Err(fault("BAD_PROXY", format!("\"{proxy}\" is not an http proxy address."))),
    }
}

/// Sends one request and reads the head of its response.
fn send_once(
    url: &Url,
    method: &str,
    headers: &[(String, String)],
    payload: Option<&Payload>,
    options: &Options,
    stage: &mut Stage,
) -> io::Result<(Connection, Head, Marks)> {
    *stage = Stage::Prepare;
    for (name, value) in headers {
        if !is_token(name) {
            return Err(fault("INVALID_HEADER", format!("\"{name}\" is not a valid header name.")));
        }
        if value.contains(['\r', '\n', '\0']) {
            return Err(fault("INVALID_HEADER", format!("The value of {name} has a line break in it.")));
        }
    }
    let secure = url.scheme() == "https";
    let proxy = proxy_for(url, options)?;
    let start = Instant::now();
    let seconds = options.timeout_seconds;
    let deadline = (seconds > 0.0).then(|| start + Duration::from_secs_f64(seconds));
    let limits = Limits { cancel: options.cancel.clone(), deadline, seconds };

    let near = proxy.as_ref().unwrap_or(url);
    let host = near.host_str().unwrap_or_default();
    *stage = if proxy.is_some() { Stage::Connect } else { Stage::Dns };
    let addresses = find_host(host, near.port_or_known_default().unwrap_or(80), &limits)?;
    let dns = Instant::now();

    *stage = Stage::Connect;
    let mut socket = Socket::new(connect(addresses, &limits)?, limits)?;
    let proxy_login = proxy.as_ref().and_then(login_of);
    if secure && proxy.is_some() {
        let target = format!("{}:{}", url.host_str().unwrap_or_default(), url.port_or_known_default().unwrap_or(443));
        let login = proxy_login.as_ref().map(|l| format!("Proxy-Authorization: {l}\r\n")).unwrap_or_default();
        socket.write_all(format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n{login}\r\n").as_bytes())?;
        let reply = read_head(&mut socket)?;
        if !(200..300).contains(&reply.status) {
            return Err(fault("PROXY_REFUSED", format!("The proxy answered {} {}.", reply.status, reply.reason)));
        }
    }
    let connected = Instant::now();

    let mut connection = if secure {
        *stage = Stage::Tls;
        let name = url.host_str().unwrap_or_default().trim_matches(['[', ']']).to_owned();
        let name = ServerName::try_from(name).map_err(io::Error::other)?;
        let mut tls = ClientConnection::new(Arc::new(tls_config(url, options)?), name).map_err(io::Error::other)?;
        while tls.is_handshaking() {
            tls.complete_io(&mut socket)?;
        }
        Connection::Tls(Box::new(tls), socket)
    } else {
        Connection::Plain(socket)
    };
    let tls = Instant::now();

    *stage = Stage::Response;
    let through_proxy = proxy.is_some() && !secure;
    let target = if through_proxy { url.as_str() } else { &url[Position::BeforePath..Position::AfterQuery] };
    let mut head = format!("{method} {target} HTTP/1.1\r\n");
    let login = proxy_login.filter(|_| through_proxy).map(|login| ("Proxy-Authorization".to_owned(), login));
    for (name, value) in headers.iter().chain(&login) {
        head += &format!("{name}: {value}\r\n");
    }
    head += "\r\n";
    let chunked = headers.iter().any(|(n, v)| n.eq_ignore_ascii_case("transfer-encoding") && v.to_lowercase().contains("chunked"));
    let upload = upload(&mut connection, head.as_bytes(), payload, chunked);
    let head = match (upload, read_head(&mut connection)) {
        (_, Ok(head)) => head,
        // The answer matters most, so an upload error counts only when there is no answer.
        (Err(error), Err(_)) | (Ok(()), Err(error)) => return Err(error),
    };
    connection.limits().deadline = None;
    Ok((connection, head, Marks { start, dns, connect: connected, tls, headers: Instant::now() }))
}

fn upload(connection: &mut Connection, head: &[u8], payload: Option<&Payload>, chunked: bool) -> io::Result<()> {
    if !connection.send(head)? {
        return Ok(());
    }
    let Some(payload) = payload else { return Ok(()) };
    let mut from = payload.open()?;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        connection.limits().check()?;
        let count = from.read(&mut buffer)?;
        let going = if chunked {
            let mut chunk = format!("{count:x}\r\n").into_bytes();
            chunk.extend_from_slice(&buffer[..count]);
            chunk.extend_from_slice(b"\r\n");
            connection.send(&chunk)?
        } else {
            connection.send(&buffer[..count])?
        };
        if count == 0 || !going {
            return Ok(());
        }
    }
}

fn ms(from: Instant, to: Instant) -> f64 {
    (to - from).as_secs_f64() * 1000.0
}

fn reason_for(status: u16) -> &'static str {
    match status {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        422 => "Unprocessable Content",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

/// The part of the text that fits in the limit, cut between two characters.
fn start_of(text: &str, limit: usize) -> &str {
    let mut end = limit.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    &text[..end]
}

/// Sends a prepared request, follows redirects, and writes the response body to a file.
pub fn send(prepared: Prepared, options: &Options) -> Result<HttpResponse, Box<HttpFailure>> {
    let mut stage = Stage::Prepare;
    let mut url = prepared.url.clone();
    let mut sent = Sent { method: prepared.method.clone(), url: url.to_string(), headers: prepared.headers.clone(), body: String::new() };
    exchange(prepared, options, &mut url, &mut stage, &mut sent).map_err(|error| {
        let host = host_of(&url);
        let (mut code, mut message) = describe(&error, url.host_str().unwrap_or_default());
        if stage == Stage::Download && code == "IO_ERROR" {
            code = "BAD_BODY".into();
            message = format!("The response body could not be read. {message}.");
        }
        Box::new(HttpFailure { stage, code, message, host, sent })
    })
}

fn exchange(prepared: Prepared, options: &Options, url: &mut Url, stage: &mut Stage, sent: &mut Sent) -> io::Result<HttpResponse> {
    let began = Instant::now();
    let Prepared { mut method, mut headers, body, credential_headers, .. } = prepared;
    let mut payload = Payload::new(&body).map_err(|message| fault("NO_FILE", message))?;
    let mut redirects: Vec<Redirect> = vec![];
    loop {
        let has = |name: &str| headers.iter().any(|(existing, _)| existing.eq_ignore_ascii_case(name));
        let mut wire: Vec<(String, String)> = vec![];
        if !has("host") {
            wire.push(("Host".into(), host_of(url)));
        }
        wire.extend(headers.iter().cloned());
        let mut add = |name: &str, value: String| {
            if !has(name) {
                wire.push((name.into(), value));
            }
        };
        add("User-Agent", "TriCurlAtops".into());
        add("Accept", "*/*".into());
        add("Accept-Encoding", "gzip, deflate, br, zstd".into());
        if let Some(kind) = payload.as_ref().and_then(|p| p.content_type.clone()) {
            add("Content-Type", kind);
        }
        if !has("transfer-encoding") && (payload.is_some() || ["POST", "PUT", "PATCH"].contains(&method.as_str())) {
            add("Content-Length", payload.as_ref().map_or(0, |p| p.length).to_string());
        }
        add("Connection", "close".into());
        let preview = payload.as_ref().map_or("", |p| start_of(&p.preview, PREVIEW_BYTES)).to_owned();
        *sent = Sent { method: method.clone(), url: url.to_string(), headers: wire, body: preview };

        let (connection, mut head, marks) = send_once(url, &method, &sent.headers, payload.as_ref(), options, stage)?;
        *stage = Stage::Download;
        let status = head.status;
        let location = head.get("location").filter(|_| matches!(status, 301 | 302 | 303 | 307 | 308)).map(str::to_owned);
        if let Some(location) = location.filter(|_| options.follow_redirects) {
            redirects.push(Redirect { status, url: url.to_string() });
            if redirects.len() > MAX_REDIRECTS {
                return Err(fault("TOO_MANY_REDIRECTS", format!("The server redirected more than {MAX_REDIRECTS} times.")));
            }
            let next = url.join(&location).ok().filter(|next| matches!(next.scheme(), "http" | "https"));
            let Some(mut next) = next else {
                return Err(fault("BAD_REDIRECT", format!("The server redirected to \"{location}\", which is not a web address.")));
            };
            next.set_fragment(None);
            // Browsers and cURL turn a redirected POST into a GET, except for 307 and 308.
            if (status == 303 && method != "HEAD") || (status < 303 && method == "POST") {
                method = "GET".into();
                payload = None;
                headers.retain(|(name, _)| {
                    let name = name.to_lowercase();
                    !name.starts_with("content-") && name != "transfer-encoding"
                });
            }
            let same_origin = next.origin() == url.origin();
            headers.retain(|(name, _)| {
                let name = name.to_lowercase();
                name != "host" && (same_origin || !credential_headers.contains(&name))
            });
            *url = next;
            continue;
        }

        let bodyless = method == "HEAD" || matches!(status, 204 | 304);
        let encodings = head.get("content-encoding").unwrap_or_default().to_owned();
        let incoming = Incoming::new(connection, &mut head, bodyless)?;
        let mut body = decoded(Box::new(incoming), &encodings)?;
        let mut file = File::create(&options.body_file)?;
        let body_bytes = io::copy(&mut body, &mut file)?;
        let end = Instant::now();
        let status_text = if head.reason.is_empty() { reason_for(status).into() } else { head.reason };
        return Ok(HttpResponse {
            status,
            status_text,
            headers: head.headers,
            redirects,
            timing: Timing {
                dns: ms(marks.start, marks.dns),
                connect: ms(marks.dns, marks.connect),
                tls: ms(marks.connect, marks.tls),
                wait: ms(marks.tls, marks.headers),
                download: ms(marks.headers, end),
                total: ms(began, end),
            },
            body_bytes,
            sent: sent.clone(),
        });
    }
}

/// Reads a saved body for display. Only the first part of a long text body is returned.
pub fn view_body(file: &Path, bytes: u64, content_type: &str) -> Res<BodyView> {
    if bytes == 0 {
        return Ok(BodyView::Empty);
    }
    let mut data = vec![];
    File::open(file).and_then(|f| f.take(DISPLAY_LIMIT_BYTES as u64).read_to_end(&mut data)).map_err(crate::store::at(file))?;
    let truncated = bytes > data.len() as u64;
    let lower = content_type.to_lowercase();
    if lower.starts_with("image/") && !truncated {
        return Ok(BodyView::Image(data));
    }
    let charset = lower.split("charset=").nth(1).and_then(|rest| rest.split(';').next()).unwrap_or("utf-8");
    let encoding = encoding_rs::Encoding::for_label(charset.trim_matches(['"', ' ']).as_bytes()).unwrap_or(encoding_rs::UTF_8);
    let wide = encoding == encoding_rs::UTF_16LE || encoding == encoding_rs::UTF_16BE;
    if !wide && data.iter().take(8000).any(|b| *b == 0) {
        return Ok(BodyView::Binary);
    }
    let mut decoder = encoding.new_decoder();
    let mut text = String::with_capacity(decoder.max_utf8_buffer_length(data.len()).unwrap_or(data.len() * 3));
    // Saying that more is to come drops a character that the limit cut in half.
    let _ = decoder.decode_to_string(&data, &mut text, !truncated);
    text.shrink_to_fit();
    Ok(BodyView::Text { text, truncated })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_bypass_list() {
        for (list, url, want) in [
            ("localhost,127.0.0.1", "http://localhost:80", true),
            (".a.test", "https://api.a.test", true),
            ("a.test", "https://nota.test", false),
            ("a.test:81", "http://a.test:81", true),
            ("*", "https://x.test", true),
            ("", "https://x.test", false),
        ] {
            assert_eq!(bypasses_proxy(&Url::parse(url).unwrap(), list), want, "{list} {url}");
        }
    }

    #[test]
    fn reads_chunks_in_any_split() {
        struct Slow<'a>(&'a [u8]);
        impl Read for Slow<'_> {
            fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
                self.0.read(&mut out[..1])
            }
        }
        let head =
            || Head { status: 200, reason: String::new(), headers: vec![("Transfer-Encoding".into(), "chunked".into())], rest: vec![] };
        let mut text = String::new();
        let whole = Slow(b"4;x=y\r\nWiki\r\nA\r\npedia in c\r\n0\r\nT: 1\r\n\r\n");
        Incoming::new(whole, &mut head(), false).unwrap().read_to_string(&mut text).unwrap();
        assert_eq!(text, "Wikipedia in c");
        let cut = Slow(b"4\r\nWi");
        assert!(Incoming::new(cut, &mut head(), false).unwrap().read_to_end(&mut vec![]).is_err());
    }
}
