//! Google Cast (Chromecast, Google TV, Nest, Cast TVs) over CASTV2: TLS to port 8009,
//! length-prefixed protobuf `CastMessage`s with JSON payloads. Launches Aura's TV screen when
//! its app id is set (lyrics, colours, up next), otherwise Google's standard media receiver.

use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

pub const DEFAULT_APP: &str = "CC1AD845";
const NS_CONN: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEART: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECV: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
pub const NS_AURA: &str = "urn:x-cast:app.aura";

fn varint(buf: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            buf.push(b);
            return;
        }
        buf.push(b | 0x80);
    }
}

fn field_str(buf: &mut Vec<u8>, field: u64, s: &str) {
    varint(buf, (field << 3) | 2);
    varint(buf, s.len() as u64);
    buf.extend_from_slice(s.as_bytes());
}

/// CastMessage { protocol_version=0, source_id, destination_id, namespace, payload_type=STRING, payload_utf8 }.
pub fn encode(src: &str, dst: &str, ns: &str, payload: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(payload.len() + 96);
    varint(&mut m, 1 << 3);
    varint(&mut m, 0);
    field_str(&mut m, 2, src);
    field_str(&mut m, 3, dst);
    field_str(&mut m, 4, ns);
    varint(&mut m, 5 << 3);
    varint(&mut m, 0);
    field_str(&mut m, 6, payload);
    let mut out = (m.len() as u32).to_be_bytes().to_vec();
    out.extend(m);
    out
}

#[derive(Debug, Default, PartialEq)]
pub struct Message {
    pub source: String,
    pub dest: String,
    pub ns: String,
    pub payload: String,
}

pub fn decode(b: &[u8]) -> Option<Message> {
    let mut m = Message::default();
    let mut i = 0;
    let read_varint = |i: &mut usize| -> Option<u64> {
        let mut v = 0u64;
        let mut shift = 0;
        loop {
            let byte = *b.get(*i)?;
            *i += 1;
            v |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Some(v);
            }
            shift += 7;
            if shift > 63 {
                return None;
            }
        }
    };
    while i < b.len() {
        let key = read_varint(&mut i)?;
        match key & 7 {
            0 => {
                read_varint(&mut i)?;
            }
            2 => {
                let len = read_varint(&mut i)? as usize;
                let s = b.get(i..i + len)?;
                i += len;
                let s = String::from_utf8_lossy(s).to_string();
                match key >> 3 {
                    2 => m.source = s,
                    3 => m.dest = s,
                    4 => m.ns = s,
                    6 => m.payload = s,
                    _ => {}
                }
            }
            _ => return None,
        }
    }
    Some(m)
}

pub struct Conn {
    tls: native_tls::TlsStream<TcpStream>,
    buf: Vec<u8>,
    req: u64,
    last_ping: Instant,
    pub last_heard: Instant,
}

impl Conn {
    pub fn open(ip: IpAddr, port: u16) -> Result<Self, String> {
        let tcp = TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_secs(5)).map_err(|e| format!("can't connect ({e})"))?;
        tcp.set_nodelay(true).ok();
        let raw = tcp.try_clone().map_err(|e| e.to_string())?;
        // Cast devices use self-signed certificates; the connection is still encrypted.
        let connector = native_tls::TlsConnector::builder()
            .danger_accept_invalid_certs(true)
            .danger_accept_invalid_hostnames(true)
            .build()
            .map_err(|e| e.to_string())?;
        tcp.set_read_timeout(Some(Duration::from_secs(5))).ok();
        let tls = connector.connect("cast", tcp).map_err(|e| format!("secure connection failed ({e})"))?;
        // Non-blocking from here on: one thread reads, writes and pings without a reader thread.
        raw.set_read_timeout(None).ok();
        raw.set_nonblocking(true).map_err(|e| e.to_string())?;
        let mut c = Conn { tls, buf: Vec::new(), req: 0, last_ping: Instant::now(), last_heard: Instant::now() };
        c.send("receiver-0", NS_CONN, &json!({ "type": "CONNECT" }))?;
        Ok(c)
    }

    pub fn next_id(&mut self) -> u64 {
        self.req += 1;
        self.req
    }

    pub fn send(&mut self, dst: &str, ns: &str, payload: &Value) -> Result<(), String> {
        let frame = encode("sender-0", dst, ns, &payload.to_string());
        let mut off = 0;
        let until = Instant::now() + Duration::from_secs(5);
        while off < frame.len() {
            match self.tls.write(&frame[off..]) {
                Ok(n) => off += n,
                Err(e) if e.kind() == ErrorKind::WouldBlock => {
                    if Instant::now() > until {
                        return Err("send timed out".into());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(e) => return Err(format!("connection lost ({e})")),
            }
        }
        let _ = self.tls.flush();
        Ok(())
    }

    /// Reads whatever arrived; answers pings; keeps ours going. Never blocks.
    pub fn poll(&mut self) -> Result<Vec<Message>, String> {
        let mut tmp = [0u8; 8192];
        loop {
            match self.tls.read(&mut tmp) {
                Ok(0) => return Err("the device closed the connection".into()),
                Ok(n) => self.buf.extend_from_slice(&tmp[..n]),
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(format!("connection lost ({e})")),
            }
        }
        let mut out = Vec::new();
        while self.buf.len() >= 4 {
            let len = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
            if len > 1 << 20 {
                return Err("bad message from the device".into());
            }
            if self.buf.len() < 4 + len {
                break;
            }
            let body: Vec<u8> = self.buf.drain(..4 + len).skip(4).collect();
            if let Some(m) = decode(&body) {
                self.last_heard = Instant::now();
                if m.ns == NS_HEART && m.payload.contains("\"PING\"") {
                    let _ = self.send(&m.source.clone(), NS_HEART, &json!({ "type": "PONG" }));
                    continue;
                }
                out.push(m);
            }
        }
        if self.last_ping.elapsed() > Duration::from_secs(5) {
            self.last_ping = Instant::now();
            self.send("receiver-0", NS_HEART, &json!({ "type": "PING" }))?;
        }
        if self.last_heard.elapsed() > Duration::from_secs(20) {
            return Err("the device stopped answering".into());
        }
        Ok(out)
    }

    /// Waits up to `timeout` for a message that `want` accepts.
    pub fn wait_for(&mut self, timeout: Duration, mut want: impl FnMut(&Message, &Value) -> bool) -> Result<Value, String> {
        let until = Instant::now() + timeout;
        while Instant::now() < until {
            for m in self.poll()? {
                let v: Value = serde_json::from_str(&m.payload).unwrap_or(Value::Null);
                if want(&m, &v) {
                    return Ok(v);
                }
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        Err("the device didn't answer in time".into())
    }

    /// Starts (or joins) a receiver app; returns its transport id and the device volume.
    pub fn launch(&mut self, app: &str) -> Result<(String, Option<f64>), String> {
        let id = self.next_id();
        self.send("receiver-0", NS_RECV, &json!({ "type": "LAUNCH", "appId": app, "requestId": id }))?;
        let v = self.wait_for(Duration::from_secs(20), |m, v| {
            m.ns == NS_RECV
                && (v["type"] == "LAUNCH_ERROR"
                    || v["status"]["applications"].as_array().is_some_and(|a| a.iter().any(|x| x["appId"] == app && x["transportId"].is_string())))
        })?;
        if v["type"] == "LAUNCH_ERROR" {
            return Err(format!("couldn't open the app ({})", v["reason"].as_str().unwrap_or("not found")));
        }
        let t = v["status"]["applications"].as_array().and_then(|a| a.iter().find(|x| x["appId"] == app)).and_then(|x| x["transportId"].as_str()).unwrap_or_default().to_owned();
        self.send(&t, NS_CONN, &json!({ "type": "CONNECT" }))?;
        Ok((t, v["status"]["volume"]["level"].as_f64()))
    }

    pub fn media(&mut self, transport: &str, mut v: Value) -> Result<u64, String> {
        let id = self.next_id();
        v["requestId"] = json!(id);
        self.send(transport, NS_MEDIA, &v)?;
        Ok(id)
    }

    pub fn receiver(&mut self, mut v: Value) -> Result<(), String> {
        let id = self.next_id();
        v["requestId"] = json!(id);
        self.send("receiver-0", NS_RECV, &v)
    }
}

pub fn ns_media() -> &'static str {
    NS_MEDIA
}
pub fn ns_receiver() -> &'static str {
    NS_RECV
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn protobuf_round_trip() {
        let f = encode("sender-0", "receiver-0", NS_HEART, r#"{"type":"PING"}"#);
        let len = u32::from_be_bytes([f[0], f[1], f[2], f[3]]) as usize;
        assert_eq!(len, f.len() - 4);
        let m = decode(&f[4..]).unwrap();
        assert_eq!(m.source, "sender-0");
        assert_eq!(m.dest, "receiver-0");
        assert_eq!(m.ns, NS_HEART);
        assert_eq!(m.payload, r#"{"type":"PING"}"#);
        // Long payloads need multi-byte lengths.
        let big = "x".repeat(300);
        assert_eq!(decode(&encode("a", "b", "c", &big)[4..]).unwrap().payload.len(), 300);
    }
}
