// Peers exchange SCALE envelopes as hex. JSON and network addresses are
// transport details and never determine a validator's signing identity.
use serde_json::Value;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpStream, ToSocketAddrs},
    time::Duration,
};
pub type Result<T> = std::result::Result<T, String>;
pub(super) const MAX_BODY: usize = 4 * 1024 * 1024;
pub fn local(port: u16) -> SocketAddrV4 {
    SocketAddrV4::new(Ipv4Addr::LOCALHOST, port)
}
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct Peer(SocketAddr);
impl From<u16> for Peer {
    fn from(port: u16) -> Self {
        Self(local(port).into())
    }
}
impl Peer {
    pub fn resolve(address: &str) -> Result<Vec<Self>> {
        let addresses: Vec<_> = match address.parse::<u16>() {
            Ok(port) => vec![Self::from(port)],
            Err(_) => address
                .to_socket_addrs()
                .map_err(|e| e.to_string())?
                .map(Self)
                .collect(),
        };
        if addresses.is_empty()
            || addresses.iter().any(|peer| {
                peer.0.port() == 0 || peer.0.ip().is_unspecified() || peer.0.ip().is_multicast()
            })
        {
            return Err("invalid remote peer address".into());
        }
        Ok(addresses)
    }
    pub fn socket(self) -> SocketAddr {
        self.0
    }
}

fn line(reader: &mut impl BufRead) -> Result<String> {
    let mut text = String::new();
    reader
        .take(8193)
        .read_line(&mut text)
        .map_err(|e| e.to_string())?;
    if text.len() > 8192 || !text.ends_with('\n') {
        return Err("invalid HTTP line".into());
    }
    Ok(text)
}
pub fn request(stream: &mut TcpStream) -> Result<(String, String, Option<String>, Vec<u8>)> {
    let mut reader = BufReader::new(stream);
    let start = line(&mut reader)?;
    let parts: Vec<_> = start.split_whitespace().collect();
    if parts.len() != 3 {
        return Err("invalid HTTP request".into());
    }
    let mut token = None;
    let mut size = 0usize;
    for _ in 0..32 {
        let field = line(&mut reader)?;
        if field.trim_end().is_empty() {
            if size > MAX_BODY {
                return Err("oversized request".into());
            }
            let mut body = vec![0; size];
            reader.read_exact(&mut body).map_err(|e| e.to_string())?;
            return Ok((parts[0].into(), parts[1].into(), token, body));
        }
        if let Some((name, value)) = field.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                size = value.trim().parse().map_err(|_| "invalid request length")?;
            }
            if name.eq_ignore_ascii_case("authorization") {
                token = value.trim().strip_prefix("Bearer ").map(str::to_owned)
            }
        }
    }
    Err("too many HTTP headers".into())
}
pub fn reply(stream: &mut TcpStream, status: u16, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    write!(stream,"HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",status,
        if status==200{"OK"}else{"Error"},bytes.len()).and_then(|_|stream.write_all(&bytes)).map_err(|e|e.to_string())
}
pub fn get(peer: impl Into<Peer>, path: &str) -> Result<Value> {
    call(peer.into(), path, None)
}
pub fn post(peer: impl Into<Peer>, path: &str, data: &[u8]) -> Result<Value> {
    if data.len() > MAX_BODY {
        return Err("oversized checkpoint message".into());
    }
    call(peer.into(), path, Some(data))
}

fn call(peer: Peer, path: &str, data: Option<&[u8]>) -> Result<Value> {
    let address = peer.socket();
    let mut stream = TcpStream::connect_timeout(&address, Duration::from_millis(500))
        .map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .map_err(|e| e.to_string())?;
    let method = if data.is_some() { "POST" } else { "GET" };
    write!(stream, "{method} {path} HTTP/1.1\r\nHost: {address}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n",data.map_or(0, |d|d.len()))
        .and_then(|_| stream.write_all(data.unwrap_or_default())).map_err(|e|e.to_string())?;
    let mut reader = BufReader::new(stream);
    if !line(&mut reader)?.starts_with("HTTP/1.1 200 ") {
        return Err("peer declined request".into());
    }
    let mut size = None;
    for _ in 0..32 {
        let field = line(&mut reader)?;
        if field.trim_end().is_empty() {
            break;
        }
        if let Some((k, v)) = field.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                size = Some(v.trim().parse::<usize>().map_err(|_| "invalid length")?)
            }
        }
    }
    let n = size
        .filter(|n| *n <= MAX_BODY)
        .ok_or("missing or oversized peer response")?;
    let mut data = vec![0; n];
    reader.read_exact(&mut data).map_err(|e| e.to_string())?;
    serde_json::from_slice(&data).map_err(|e| e.to_string())
}
