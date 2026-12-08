//! Multiplayer proxies: the TCP tunnel to a Minecraft server through an HTTP,
//! HTTPS, SOCKS4, SOCKS4a or SOCKS5 proxy.
//!
//! The proxy's kind, address, port and SOCKS5 DNS mode are saved with Horizon's
//! settings (`horizon-extras.txt`), apart from `servers.dat`. A user name and
//! password live only in this process's memory: they are typed again after a
//! restart.
use crate::extras::{Extras, ProxyKind};
use horizon_protocol::connection::{Connection, Pipe, destination};
use std::{
    io::{self, Read, Write},
    net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

/// The proxy settings the network threads use: what the player saved, plus the
/// credentials typed this session (never written anywhere).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProxyConfig {
    pub kind: ProxyKind,
    pub host: String,
    pub port: u16,
    pub dns_remote: bool,
    pub user: String,
    pub password: String,
}

impl ProxyConfig {
    pub fn from_extras(extras: &Extras) -> Self {
        Self {
            kind: extras.proxy,
            host: extras.proxy_host.clone(),
            port: extras.proxy_port,
            dns_remote: extras.proxy_dns_remote,
            ..Self::default()
        }
    }
    pub fn off(&self) -> bool {
        self.kind.off()
    }
    /// Whether the proxy resolves the Minecraft name: SOCKS4a always, SOCKS5
    /// when its DNS mode says so.
    pub fn remote_dns(&self) -> bool {
        self.kind == ProxyKind::Socks4a
            || (self.kind == ProxyKind::Socks5 && self.dns_remote)
    }
}

/// Why a proxy address is not usable, as a lang key.
pub fn host_error(host: &str) -> Option<&'static str> {
    let host = host.trim();
    if host.is_empty() {
        Some("horizon.multiplayer.proxy.host.empty")
    } else if host.chars().any(char::is_whitespace)
        || host.contains("://")
        // A colon is an IPv6 address, not a port in the address.
        || (host.contains(':') && host.parse::<std::net::IpAddr>().is_err())
    {
        Some("horizon.multiplayer.proxy.host.invalid")
    } else {
        None
    }
}

/// Why a proxy port is not usable, as a lang key.
pub fn port_error(port: &str) -> Option<&'static str> {
    match port.trim().parse::<u16>() {
        Ok(port) if port > 0 => None,
        _ => Some("horizon.multiplayer.proxy.port.invalid"),
    }
}

fn session() -> &'static Mutex<ProxyConfig> {
    static SESSION: OnceLock<Mutex<ProxyConfig>> = OnceLock::new();
    SESSION.get_or_init(|| Mutex::new(ProxyConfig::default()))
}

/// The proxy settings in force, for a connection or ping starting now.
pub fn current() -> ProxyConfig {
    session().lock().unwrap().clone()
}

/// Adopts the saved proxy settings, keeping the credentials typed this session.
pub fn sync(extras: &Extras) {
    let mut session = session().lock().unwrap();
    let (user, password) = (std::mem::take(&mut session.user), std::mem::take(&mut session.password));
    *session = ProxyConfig::from_extras(extras);
    session.user = user;
    session.password = password;
}

pub fn set_credentials(user: String, password: String) {
    let mut session = session().lock().unwrap();
    session.user = user;
    session.password = password;
}

pub fn credentials() -> (String, String) {
    let session = session().lock().unwrap();
    (session.user.clone(), session.password.clone())
}

/// An established tunnel: a plain connection, or an HTTPS proxy's TLS stream
/// relayed through a pipe (its two directions cannot own the TLS session at once).
pub enum Tunnel {
    Plain(TcpStream),
    Tls(Pipe),
}

impl Tunnel {
    /// The Minecraft connection over the tunnel.
    pub fn into_connection(self) -> Result<Connection, String> {
        match self {
            Self::Plain(stream) => Connection::from_stream(stream).map_err(|e| e.to_string()),
            Self::Tls(pipe) => Ok(Connection::local(pipe)),
        }
    }
}

/// Opens the tunnel to `host`:`port` through the proxy, returning it with the
/// host and port the Minecraft handshake names. `srv` asks for the SRV redirect
/// (not for a relayed endpoint, whose address is already concrete, nor when the
/// proxy resolves the name).
pub fn open(
    host: &str,
    port: u16,
    srv: bool,
    timeout: Duration,
    config: &ProxyConfig,
) -> Result<(Tunnel, String, u16), String> {
    let remote = config.remote_dns();
    let mut target_host = host.to_owned();
    let mut target_port = port;
    let mut addresses = Vec::new();
    if remote {
        // The proxy resolves the name: no local lookup, so no SRV redirect.
    } else if matches!(config.kind, ProxyKind::Http | ProxyKind::Https) {
        // An HTTP proxy resolves a name it is given: only the SRV redirect
        // (which may name another host and port) still has to be looked up here.
        if srv {
            (target_host, target_port) = horizon_protocol::server_redirect(host, port);
        }
    } else {
        (target_host, target_port, addresses) =
            destination(host, port, srv).map_err(|e| e.to_string())?;
    }
    let proxy_addrs: Vec<SocketAddr> = (config.host.as_str(), config.port)
        .to_socket_addrs()
        .map_err(|e| format!("Unknown proxy host {}: {e}", config.host))?
        .collect();
    if proxy_addrs.is_empty() {
        return Err(format!("Unknown proxy host {}", config.host));
    }
    let targets: Vec<Option<SocketAddr>> = if addresses.is_empty() {
        // No local address: the proxy is given the name.
        vec![None]
    } else {
        addresses.into_iter().map(Some).collect()
    };
    let mut error = String::from("The proxy has no address to reach");
    for target in targets {
        let stream = connect_any(&proxy_addrs, timeout)?;
        match tunnel_over(stream, config, &target_host, target_port, target, timeout) {
            Ok(tunnel) => return Ok((tunnel, target_host, target_port)),
            Err(e) => error = e,
        }
    }
    Err(error)
}

fn connect_any(addresses: &[SocketAddr], timeout: Duration) -> Result<TcpStream, String> {
    let mut last = String::from("The proxy has no address to reach");
    for address in addresses {
        match TcpStream::connect_timeout(address, timeout) {
            Ok(stream) => return Ok(stream),
            Err(e) => last = format!("Proxy connection failed: {e}"),
        }
    }
    Err(last)
}

fn tunnel_over(
    stream: TcpStream,
    config: &ProxyConfig,
    host: &str,
    port: u16,
    target: Option<SocketAddr>,
    timeout: Duration,
) -> Result<Tunnel, String> {
    let _ = stream.set_nodelay(true);
    stream
        .set_read_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(timeout))
        .map_err(|e| e.to_string())?;
    if config.kind == ProxyKind::Https {
        // TLS stays for the whole proxy connection: the tunnel runs inside it.
        let mut tls = tls(stream, &config.host)?;
        handshake(&mut tls, config, host, port, target)?;
        let (game, pump) = Pipe::pair();
        drop(
            std::thread::Builder::new()
                .name("horizon-proxy-tls".into())
                .spawn(move || relay(tls, pump))
                .map_err(|e| format!("Proxy relay: {e}"))?,
        );
        Ok(Tunnel::Tls(game))
    } else {
        let mut stream = stream;
        handshake(&mut stream, config, host, port, target)?;
        // The caller sets the timeout the connection needs.
        let _ = stream.set_read_timeout(None);
        let _ = stream.set_write_timeout(None);
        Ok(Tunnel::Plain(stream))
    }
}

fn tls(
    stream: TcpStream,
    host: &str,
) -> Result<rustls::StreamOwned<rustls::ClientConnection, TcpStream>, String> {
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .map_err(|e| e.to_string())?
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(host.to_owned())
        .map_err(|_| format!("Invalid proxy name {host}"))?;
    let connection =
        rustls::ClientConnection::new(Arc::new(config), name).map_err(|e| e.to_string())?;
    Ok(rustls::StreamOwned::new(connection, stream))
}

/// Moves plaintext between the TLS session and the game's end of `pipe`: one
/// thread owns the TLS connection, so reads and writes never deadlock.
fn relay(
    mut tls: rustls::StreamOwned<rustls::ClientConnection, TcpStream>,
    mut pipe: Pipe,
) {
    let _ = tls.sock.set_read_timeout(Some(Duration::from_millis(10)));
    pipe.set_nonblocking(true);
    let mut buffer = [0u8; 16 * 1024];
    loop {
        // Game -> proxy.
        match pipe.read(&mut buffer) {
            Ok(0) => {
                tls.conn.send_close_notify();
                let _ = tls.flush();
                break;
            }
            Ok(len) => {
                if tls.write_all(&buffer[..len]).is_err() {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {}
            Err(_) => break,
        }
        if tls.conn.wants_write() && tls.flush().is_err() {
            break;
        }
        // Proxy -> game.
        match tls.read(&mut buffer) {
            Ok(0) => break,
            Ok(len) => {
                if pipe.write_all(&buffer[..len]).is_err() {
                    break;
                }
            }
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {}
            Err(_) => break,
        }
    }
    pipe.shutdown();
}

fn handshake<S: Read + Write>(
    stream: &mut S,
    config: &ProxyConfig,
    host: &str,
    port: u16,
    target: Option<SocketAddr>,
) -> Result<(), String> {
    match config.kind {
        ProxyKind::Http | ProxyKind::Https => http_connect(stream, config, host, port, target),
        ProxyKind::Socks4 | ProxyKind::Socks4a => socks4(stream, config, host, port, target),
        ProxyKind::Socks5 => socks5(stream, config, host, port, target),
        ProxyKind::None => Ok(()),
    }
}

/// `host:port`, an IPv6 host in brackets.
fn authority(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn http_connect<S: Read + Write>(
    stream: &mut S,
    config: &ProxyConfig,
    host: &str,
    port: u16,
    target: Option<SocketAddr>,
) -> Result<(), String> {
    // A locally resolved address is dialed as it is; a name is the proxy's to resolve.
    let (host, port) = match target {
        Some(address) => (address.ip().to_string(), address.port()),
        None => (host.to_owned(), port),
    };
    let authority = authority(&host, port);
    let mut request = format!("CONNECT {authority} HTTP/1.1\r\nHost: {authority}\r\n");
    if !config.user.is_empty() || !config.password.is_empty() {
        let token = crate::lan::base64(format!("{}:{}", config.user, config.password).as_bytes());
        request.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    request.push_str("\r\n");
    stream
        .write_all(request.as_bytes())
        .and_then(|()| stream.flush())
        .map_err(|e| format!("Proxy connection failed: {e}"))?;
    let head = read_http_head(stream)?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or(0);
    match status {
        200..=299 => Ok(()),
        407 => Err("The proxy rejected the user name or password".into()),
        _ => Err(format!(
            "The proxy refused the tunnel ({})",
            head.lines().next().unwrap_or("no reply").trim()
        )),
    }
}

fn read_http_head(stream: &mut impl Read) -> Result<String, String> {
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while head.len() < 16 * 1024 {
        stream
            .read_exact(&mut byte)
            .map_err(|e| format!("Proxy connection failed: {e}"))?;
        head.push(byte[0]);
        if head.ends_with(b"\r\n\r\n") {
            return Ok(String::from_utf8_lossy(&head).into_owned());
        }
    }
    Err("The proxy sent no reply".into())
}

fn socks4<S: Read + Write>(
    stream: &mut S,
    config: &ProxyConfig,
    host: &str,
    port: u16,
    target: Option<SocketAddr>,
) -> Result<(), String> {
    let remote = config.kind == ProxyKind::Socks4a || target.is_none();
    let ip = match target {
        Some(address) => match address.ip() {
            IpAddr::V4(ip) => ip.octets(),
            IpAddr::V6(_) => return Err("SOCKS4 needs an IPv4 address".into()),
        },
        None => [0, 0, 0, 1],
    };
    let mut request = vec![4, 1];
    request.extend(port.to_be_bytes());
    request.extend(ip);
    request.extend(config.user.bytes().take(255));
    request.push(0);
    if remote {
        request.extend(host.bytes().take(255));
        request.push(0);
    }
    stream
        .write_all(&request)
        .and_then(|()| stream.flush())
        .map_err(|e| format!("Proxy connection failed: {e}"))?;
    let mut reply = [0u8; 8];
    stream
        .read_exact(&mut reply)
        .map_err(|e| format!("Proxy connection failed: {e}"))?;
    match reply[1] {
        0x5a => Ok(()),
        0x5b => Err("The proxy rejected the tunnel".into()),
        0x5c => Err("The proxy needs an identd service".into()),
        0x5d => Err("The proxy rejected the user id".into()),
        code => Err(format!("The proxy refused the tunnel (code {code})")),
    }
}

fn socks5<S: Read + Write>(
    stream: &mut S,
    config: &ProxyConfig,
    host: &str,
    port: u16,
    target: Option<SocketAddr>,
) -> Result<(), String> {
    let e = |e: io::Error| format!("Proxy connection failed: {e}");
    let credentials = !config.user.is_empty() || !config.password.is_empty();
    let mut greeting = vec![5, if credentials { 2 } else { 1 }, 0];
    if credentials {
        greeting.push(2);
    }
    stream.write_all(&greeting).and_then(|()| stream.flush()).map_err(e)?;
    let mut choice = [0u8; 2];
    stream.read_exact(&mut choice).map_err(e)?;
    if choice[0] != 5 {
        return Err("The proxy is not a SOCKS5 proxy".into());
    }
    match choice[1] {
        0 => {}
        2 if credentials => {
            let (user, password) = (config.user.as_bytes(), config.password.as_bytes());
            let mut auth = vec![1, user.len().min(255) as u8];
            auth.extend(user.iter().take(255));
            auth.push(password.len().min(255) as u8);
            auth.extend(password.iter().take(255));
            stream.write_all(&auth).and_then(|()| stream.flush()).map_err(e)?;
            let mut reply = [0u8; 2];
            stream.read_exact(&mut reply).map_err(e)?;
            if reply[1] != 0 {
                return Err("The proxy rejected the user name or password".into());
            }
        }
        0xff => return Err("The proxy accepts none of the authentication methods".into()),
        method => return Err(format!("The proxy wants authentication method {method}")),
    }
    let mut request = vec![5, 1, 0];
    match target {
        Some(address) => match address.ip() {
            IpAddr::V4(ip) => {
                request.push(1);
                request.extend(ip.octets());
            }
            IpAddr::V6(ip) => {
                request.push(4);
                request.extend(ip.octets());
            }
        },
        None => {
            request.push(3);
            let name = host.as_bytes();
            request.push(name.len().min(255) as u8);
            request.extend(name.iter().take(255));
        }
    }
    request.extend(port.to_be_bytes());
    stream
        .write_all(&request)
        .and_then(|()| stream.flush())
        .map_err(e)?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).map_err(e)?;
    if head[0] != 5 {
        return Err("The proxy is not a SOCKS5 proxy".into());
    }
    let reason = match head[1] {
        0 => {
            // The bound address is read to leave the stream at the tunnel.
            let len = match head[3] {
                1 => 4,
                4 => 16,
                3 => {
                    let mut len = [0u8; 1];
                    stream.read_exact(&mut len).map_err(e)?;
                    len[0] as usize
                }
                other => return Err(format!("Unknown SOCKS5 address type {other}")),
            };
            let mut rest = vec![0u8; len + 2];
            stream.read_exact(&mut rest).map_err(e)?;
            return Ok(());
        }
        1 => "The proxy failed".into(),
        2 => "The proxy does not allow the tunnel".into(),
        3 => "The proxy could not reach the network".into(),
        4 => "The proxy could not reach the server".into(),
        5 => "The server refused the connection".into(),
        6 => "The tunnel timed out".into(),
        7 => "The proxy does not support CONNECT".into(),
        8 => "The proxy does not support the address type".into(),
        code => format!("The proxy refused the tunnel (code {code})"),
    };
    Err(reason)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// A destination that reads what the handshake wrote and answers as a
    /// proxy does: (written request, reply).
    struct Fake {
        written: Vec<u8>,
        reply: Cursor<Vec<u8>>,
    }
    impl Fake {
        fn new(reply: &[u8]) -> Self {
            Self {
                written: Vec::new(),
                reply: Cursor::new(reply.to_vec()),
            }
        }
    }
    impl Write for Fake {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            self.written.extend_from_slice(data);
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    impl Read for Fake {
        fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
            self.reply.read(out)
        }
    }

    fn config(kind: ProxyKind) -> ProxyConfig {
        ProxyConfig {
            kind,
            host: "proxy.example".into(),
            port: 8080,
            ..ProxyConfig::default()
        }
    }

    /// HTTP CONNECT names the resolved address, and a 200 is the tunnel.
    #[test]
    fn http_connect_dials_the_address() {
        let mut fake = Fake::new(b"HTTP/1.1 200 Connection established\r\n\r\n");
        let target: SocketAddr = "203.0.113.7:25565".parse().unwrap();
        http_connect(&mut fake, &config(ProxyKind::Http), "play.example.org", 25565, Some(target))
            .unwrap();
        let text = String::from_utf8_lossy(&fake.written);
        assert!(text.starts_with("CONNECT 203.0.113.7:25565 HTTP/1.1\r\n"), "{text}");
    }

    /// A name goes to the proxy as it is, IPv6 in brackets.
    #[test]
    fn http_connect_keeps_a_name_and_brackets_ipv6() {
        let mut fake = Fake::new(b"HTTP/1.1 200 OK\r\n\r\n");
        http_connect(&mut fake, &config(ProxyKind::Http), "play.example.org", 25565, None).unwrap();
        assert!(
            String::from_utf8_lossy(&fake.written)
                .starts_with("CONNECT play.example.org:25565 HTTP/1.1\r\n")
        );
        let mut fake = Fake::new(b"HTTP/1.1 200 OK\r\n\r\n");
        let target: SocketAddr = "[::1]:25570".parse().unwrap();
        http_connect(&mut fake, &config(ProxyKind::Https), "::1", 25570, Some(target)).unwrap();
        assert!(
            String::from_utf8_lossy(&fake.written).starts_with("CONNECT [::1]:25570 HTTP/1.1\r\n")
        );
    }

    /// 407 is a credentials problem, another code a refused tunnel.
    #[test]
    fn http_connect_reports_rejections() {
        let mut fake = Fake::new(b"HTTP/1.1 407 Proxy Authentication Required\r\n\r\n");
        assert!(http_connect(&mut fake, &config(ProxyKind::Http), "h", 1, None)
            .unwrap_err()
            .contains("user name or password"));
        let mut fake = Fake::new(b"HTTP/1.1 403 Forbidden\r\n\r\n");
        assert!(http_connect(&mut fake, &config(ProxyKind::Http), "h", 1, None)
            .unwrap_err()
            .contains("403"));
    }

    /// SOCKS4 sends its IPv4 target and user id; SOCKS4a a name after 0.0.0.1.
    #[test]
    fn socks4_and_4a_carry_the_right_target() {
        let reply = [0, 0x5a, 0, 0, 0, 0, 0, 0];
        let mut fake = Fake::new(&reply);
        let target: SocketAddr = "203.0.113.7:25565".parse().unwrap();
        let mut c = config(ProxyKind::Socks4);
        c.user = "me".into();
        socks4(&mut fake, &c, "play.example.org", 25565, Some(target)).unwrap();
        assert_eq!(&fake.written[..8], &[4, 1, 0x63, 0xdd, 203, 0, 113, 7]);
        assert_eq!(&fake.written[8..], b"me\0");

        let mut fake = Fake::new(&reply);
        socks4(&mut fake, &config(ProxyKind::Socks4a), "play.example.org", 25565, None).unwrap();
        assert_eq!(&fake.written[..8], &[4, 1, 0x63, 0xdd, 0, 0, 0, 1]);
        assert_eq!(&fake.written[8..], b"\0play.example.org\0");
    }

    /// SOCKS5 greets, then asks for the target as an address or a name.
    #[test]
    fn socks5_asks_for_address_or_name() {
        // No auth, connect granted with an IPv4 bound address.
        let mut fake = Fake::new(&[5, 0, 5, 0, 0, 1, 127, 0, 0, 1, 0, 0]);
        let target: SocketAddr = "203.0.113.7:25565".parse().unwrap();
        socks5(&mut fake, &config(ProxyKind::Socks5), "play.example.org", 25565, Some(target))
            .unwrap();
        assert_eq!(&fake.written[..3], &[5, 1, 0]);
        assert_eq!(&fake.written[3..], &[5, 1, 0, 1, 203, 0, 113, 7, 0x63, 0xdd]);

        let mut fake = Fake::new(&[5, 0, 5, 0, 0, 1, 0, 0, 0, 0, 0, 0]);
        socks5(&mut fake, &config(ProxyKind::Socks5), "play.example.org", 25565, None).unwrap();
        assert_eq!(&fake.written[3..6], &[5, 1, 0]);
        assert_eq!(fake.written[6], 3);
        assert_eq!(fake.written[7], "play.example.org".len() as u8);
        assert_eq!(&fake.written[8..8 + 16], b"play.example.org");
    }

    /// A saved proxy keeps its fields, and an invalid port or host is refused.
    #[test]
    fn proxy_settings_round_trip_through_the_extras_file() {
        let mut extras = Extras::default();
        extras.proxy = ProxyKind::Socks5;
        extras.proxy_host = "127.0.0.1".into();
        extras.proxy_port = 1080;
        extras.proxy_dns_remote = true;
        let again = Extras::parse(&extras.serialize());
        assert_eq!(again.proxy, ProxyKind::Socks5);
        assert_eq!(again.proxy_host, "127.0.0.1");
        assert_eq!(again.proxy_port, 1080);
        assert!(again.proxy_dns_remote);
        assert!(host_error("").is_some());
        assert!(host_error("http://proxy").is_some());
        assert!(host_error("proxy.example").is_none());
        assert!(port_error("0").is_some());
        assert!(port_error("65536").is_some());
        assert!(port_error("8080").is_none());
    }
}
