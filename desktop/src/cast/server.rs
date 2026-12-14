//! A tiny HTTP server on the LAN so TVs and speakers can fetch what Aura plays: songs on this PC
//! (with Range, so receivers can seek), streams proxied from the internet (many DLNA receivers
//! can't do https or redirects), and cover art.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use parking_lot::Mutex;

#[derive(Clone)]
enum Item {
    File { path: PathBuf, mime: String },
    Remote { url: String, mime: String },
    Bytes { data: Arc<Vec<u8>>, mime: String },
}

pub struct MediaServer {
    port: u16,
    items: Arc<Mutex<HashMap<String, Item>>>,
    seq: Mutex<u64>,
}

impl MediaServer {
    /// Starts on a free port (all interfaces, so receivers on the LAN can reach it).
    pub fn start() -> Result<Arc<Self>, String> {
        let listener = TcpListener::bind(("0.0.0.0", 0)).map_err(|e| format!("Couldn't start the media server: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let me = Arc::new(MediaServer { port, items: Arc::new(Mutex::new(HashMap::new())), seq: Mutex::new(0) });
        let items = me.items.clone();
        std::thread::Builder::new()
            .name("aura-media-server".into())
            .spawn(move || {
                for conn in listener.incoming().flatten() {
                    let items = items.clone();
                    std::thread::spawn(move || {
                        let _ = handle(conn, &items);
                    });
                }
            })
            .map_err(|e| e.to_string())?;
        crate::log::line(format!("media server on port {port}"));
        Ok(me)
    }

    fn token(&self) -> String {
        let mut s = self.seq.lock();
        *s += 1;
        let salt = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as u64).unwrap_or(0);
        format!("{:x}{:x}", *s, salt & 0xffff_ffff)
    }

    fn put(&self, item: Item, ext: &str, host: &str) -> String {
        let t = self.token();
        self.items.lock().insert(t.clone(), item);
        format!("http://{host}:{}/m/{t}.{ext}", self.port)
    }

    pub fn serve_file(&self, path: PathBuf, mime: &str, ext: &str, host: &str) -> String {
        self.put(Item::File { path, mime: mime.into() }, ext, host)
    }
    pub fn serve_remote(&self, url: &str, mime: &str, ext: &str, host: &str) -> String {
        self.put(Item::Remote { url: url.into(), mime: mime.into() }, ext, host)
    }
    pub fn serve_bytes(&self, data: Vec<u8>, mime: &str, ext: &str, host: &str) -> String {
        self.put(Item::Bytes { data: Arc::new(data), mime: mime.into() }, ext, host)
    }
    /// Forget what was served (a new song).
    pub fn clear(&self) {
        self.items.lock().clear();
    }
}

/// The address of this PC as seen from `peer` (the interface the OS would route through).
pub fn local_ip_for(peer: std::net::IpAddr) -> Option<String> {
    let s = std::net::UdpSocket::bind(("0.0.0.0", 0)).ok()?;
    s.connect((peer, 9)).ok()?;
    Some(s.local_addr().ok()?.ip().to_string())
}

fn handle(mut conn: TcpStream, items: &Mutex<HashMap<String, Item>>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(15)))?;
    let mut reader = BufReader::new(conn.try_clone()?);
    let mut first = String::new();
    reader.read_line(&mut first)?;
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let path = parts.next().unwrap_or("").to_owned();
    let mut range: Option<(u64, Option<u64>)> = None;
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.trim().eq_ignore_ascii_case("range")
        {
            range = parse_range(v.trim());
        }
    }
    let token = path.trim_start_matches("/m/").split('.').next().unwrap_or("").to_owned();
    let item = items.lock().get(&token).cloned();
    let Some(item) = item else {
        return write!(conn, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    let head_only = method.eq_ignore_ascii_case("HEAD");
    // DLNA receivers like these headers; harmless for Chromecast.
    let dlna = "transferMode.dlna.org: Streaming\r\ncontentFeatures.dlna.org: DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000\r\nAccess-Control-Allow-Origin: *\r\n";
    match item {
        Item::Bytes { data, mime } => {
            write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\n{dlna}Connection: close\r\n\r\n", data.len())?;
            if !head_only {
                conn.write_all(&data)?;
            }
        }
        Item::File { path, mime } => {
            let mut f = std::fs::File::open(&path)?;
            let len = f.metadata()?.len();
            let (start, end) = match range {
                Some((s, e)) if s < len => (s, e.unwrap_or(len - 1).min(len - 1)),
                Some(_) => {
                    return write!(conn, "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
                None => (0, len.saturating_sub(1)),
            };
            let n = end + 1 - start;
            if range.is_some() {
                write!(conn, "HTTP/1.1 206 Partial Content\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\nContent-Length: {n}\r\n{dlna}Connection: close\r\n\r\n")?;
            } else {
                write!(conn, "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\nContent-Length: {len}\r\n{dlna}Connection: close\r\n\r\n")?;
            }
            if !head_only {
                f.seek(SeekFrom::Start(start))?;
                std::io::copy(&mut f.take(n), &mut conn)?;
            }
        }
        Item::Remote { url, mime } => {
            let agent = crate::api::agent(None);
            let mut req = agent.get(&url);
            if let Some((s, e)) = range {
                req = req.header("Range", &match e {
                    Some(e) => format!("bytes={s}-{e}"),
                    None => format!("bytes={s}-"),
                });
            }
            let res = match req.call() {
                Ok(r) => r,
                Err(e) => {
                    crate::log::line(format!("cast proxy failed: {e}"));
                    return write!(conn, "HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                }
            };
            let status = res.status().as_u16();
            let h = res.headers();
            let get = |k: &str| h.get(k).and_then(|v| v.to_str().ok()).map(str::to_owned);
            let ct = get("content-type").filter(|c| c.starts_with("audio/")).unwrap_or(mime);
            let mut head = format!("HTTP/1.1 {status} {}\r\nContent-Type: {ct}\r\nAccept-Ranges: bytes\r\n{dlna}Connection: close\r\n", if status == 206 { "Partial Content" } else { "OK" });
            if let Some(l) = get("content-length") {
                head.push_str(&format!("Content-Length: {l}\r\n"));
            }
            if let Some(r) = get("content-range") {
                head.push_str(&format!("Content-Range: {r}\r\n"));
            }
            head.push_str("\r\n");
            conn.write_all(head.as_bytes())?;
            if !head_only {
                std::io::copy(&mut res.into_body().into_reader(), &mut conn)?;
            }
        }
    }
    conn.flush()
}

fn parse_range(v: &str) -> Option<(u64, Option<u64>)> {
    let r = v.strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = r.split_once('-')?;
    let start = a.trim().parse().ok()?;
    let end = b.trim().parse().ok();
    Some((start, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(parse_range("bytes=100-"), Some((100, None)));
        assert_eq!(parse_range("bytes=0-499"), Some((0, Some(499))));
        assert_eq!(parse_range("items=1-2"), None);
    }

    #[test]
    fn serves_a_file_with_range() {
        let dir = std::env::temp_dir().join("aura-ms-test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("x.bin");
        std::fs::write(&p, (0..=255u8).collect::<Vec<_>>()).unwrap();
        let s = MediaServer::start().unwrap();
        let url = s.serve_file(p, "audio/flac", "flac", "127.0.0.1");
        let a = crate::api::agent(Some(Duration::from_secs(5)));
        let mut r = a.get(&url).header("Range", "bytes=10-19").call().unwrap();
        assert_eq!(r.status().as_u16(), 206);
        let b = r.body_mut().read_to_vec().unwrap();
        assert_eq!(b, (10..20u8).collect::<Vec<_>>());
    }
}
