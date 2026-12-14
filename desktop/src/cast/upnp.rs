//! UPnP / DLNA renderers (AV receivers, speakers, TVs): SSDP discovery, the device description,
//! AVTransport + RenderingControl over SOAP. A port of the phone's upnp.ts.

use std::net::UdpSocket;
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Renderer {
    pub udn: String,
    pub name: String,
    pub manufacturer: Option<String>,
    pub model: Option<String>,
    pub location: String,
    pub av: String,
    pub av_type: String,
    pub rc: Option<String>,
    pub rc_type: Option<String>,
    /// Yamaha MusicCast (YXC) base URL.
    pub yxc: Option<String>,
}

pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(end) = tail.find(';').filter(|e| *e < 12) else {
            out.push('&');
            rest = &tail[1..];
            continue;
        };
        let ent = &tail[1..end];
        let rep = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            e if e.starts_with("#x") || e.starts_with("#X") => u32::from_str_radix(&e[2..], 16).ok().and_then(char::from_u32),
            e if e.starts_with('#') => e[1..].parse().ok().and_then(char::from_u32),
            _ => None,
        };
        match rep {
            Some(c) => {
                out.push(c);
                rest = &tail[end + 1..];
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

pub fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&quot;".to_owned(),
            '\'' => "&apos;".to_owned(),
            c => c.to_string(),
        })
        .collect()
}

/// Every `<[ns:]name ...>inner</[ns:]name>` (case-insensitive), with the start offset.
pub fn blocks(xml: &str, name: &str) -> Vec<(usize, String)> {
    let lower = xml.to_ascii_lowercase();
    let n = name.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = lower[at..].find('<').map(|i| i + at) {
        at = i + 1;
        let rest = &lower[i + 1..];
        if rest.starts_with('/') || rest.starts_with('?') || rest.starts_with('!') {
            continue;
        }
        let tag_end = rest.find(|c: char| c == '>' || c.is_whitespace() || c == '/').unwrap_or(rest.len());
        let full = &rest[..tag_end];
        let local = full.rsplit(':').next().unwrap_or(full);
        if local != n {
            continue;
        }
        let Some(open_end) = rest.find('>') else { break };
        if rest[..open_end].ends_with('/') {
            out.push((i, String::new()));
            continue;
        }
        let body_start = i + 1 + open_end + 1;
        let close = format!("</{full}>");
        if let Some(c) = lower[body_start..].find(&close) {
            out.push((i, xml[body_start..body_start + c].to_owned()));
            at = body_start + c + close.len();
        }
    }
    out
}

pub fn tag(xml: &str, name: &str) -> Option<String> {
    blocks(xml, name).into_iter().next().map(|(_, s)| unescape(s.trim()))
}

fn last_tag(xml: &str, name: &str) -> Option<String> {
    blocks(xml, name).into_iter().last().map(|(_, s)| unescape(s.trim()))
}

pub fn resolve(rel: &str, base: &str) -> String {
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return rel.to_owned();
    }
    let scheme_end = base.find("://").map(|i| i + 3).unwrap_or(0);
    let host_end = base[scheme_end..].find('/').map(|i| i + scheme_end).unwrap_or(base.len());
    let origin = &base[..host_end];
    if rel.starts_with('/') {
        return format!("{origin}{rel}");
    }
    let path = &base[host_end..];
    let dir = match path.rfind('/') {
        Some(i) => &path[..=i],
        None => "/",
    };
    format!("{origin}{dir}{rel}")
}

pub fn parse_description(xml: &str, location: &str) -> Option<Renderer> {
    let base = tag(xml, "URLBase").filter(|s| !s.is_empty()).unwrap_or_else(|| location.to_owned());
    let services: Vec<(String, String, usize)> = blocks(xml, "service")
        .into_iter()
        .filter_map(|(at, b)| Some((tag(&b, "serviceType").unwrap_or_default(), resolve(&tag(&b, "controlURL")?, &base), at)))
        .collect();
    let av = services.iter().find(|s| s.0.contains(":service:AVTransport:"))?;
    let head = &xml[..av.2];
    let dev_start = head.rfind("<device>").or_else(|| head.rfind("<device ")).unwrap_or(0);
    let own = &head[dev_start..];
    let rc = services.iter().find(|s| s.0.contains(":service:RenderingControl:") && s.2 > dev_start);
    let pick = |n: &str| last_tag(own, n).or_else(|| last_tag(head, n)).filter(|s| !s.is_empty());
    let manufacturer = pick("manufacturer");
    let yxc = match tag(xml, "X_yxcControlURL") {
        Some(p) => Some(resolve(&p, &tag(xml, "X_URLBase").unwrap_or_else(|| location.to_owned()))),
        None if manufacturer.as_deref().is_some_and(|m| m.to_lowercase().contains("yamaha")) => {
            let scheme_end = location.find("://").map(|i| i + 3).unwrap_or(0);
            let host = location[scheme_end..].split(['/', ':']).next().unwrap_or("");
            Some(format!("http://{host}/YamahaExtendedControl/v1/"))
        }
        None => None,
    };
    Some(Renderer {
        udn: pick("UDN").unwrap_or_else(|| location.to_owned()),
        name: pick("friendlyName").or_else(|| pick("modelName")).unwrap_or_else(|| "Speaker".into()),
        manufacturer,
        model: pick("modelName"),
        location: location.to_owned(),
        av: av.1.clone(),
        av_type: av.0.clone(),
        rc: rc.map(|r| r.1.clone()),
        rc_type: rc.map(|r| r.0.clone()),
        yxc,
    })
}

/// SSDP M-SEARCH for media renderers; returns description URLs (LOCATION headers).
pub fn search(wait: Duration) -> Vec<String> {
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", 0)) else { return vec![] };
    let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
    let _ = sock.set_multicast_ttl_v4(4);
    let mut found: Vec<String> = Vec::new();
    for st in ["urn:schemas-upnp-org:device:MediaRenderer:1", "urn:schemas-upnp-org:service:AVTransport:1"] {
        let msg = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {st}\r\n\r\n");
        for _ in 0..2 {
            let _ = sock.send_to(msg.as_bytes(), "239.255.255.250:1900");
        }
    }
    let until = Instant::now() + wait;
    let mut buf = [0u8; 2048];
    while Instant::now() < until {
        if let Ok((n, _)) = sock.recv_from(&mut buf) {
            let text = String::from_utf8_lossy(&buf[..n]);
            for line in text.lines() {
                if let Some((k, v)) = line.split_once(':')
                    && k.trim().eq_ignore_ascii_case("location")
                {
                    let v = v.trim().to_owned();
                    if !found.contains(&v) {
                        found.push(v);
                    }
                }
            }
        }
    }
    found
}

pub fn describe(location: &str) -> Option<Renderer> {
    let agent = crate::api::agent(Some(Duration::from_secs(4)));
    let mut res = agent.get(location).call().ok()?;
    let xml = res.body_mut().read_to_string().ok()?;
    parse_description(&xml, location)
}

pub fn soap(url: &str, service: &str, action: &str, args: &[(&str, String)], timeout: Duration) -> Result<Vec<(String, String)>, String> {
    let body: String = args.iter().map(|(k, v)| format!("<{k}>{}</{k}>", escape(v))).collect();
    let env = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{body}</u:{action}></s:Body></s:Envelope>"
    );
    let agent = crate::api::agent(Some(timeout));
    let mut res = agent
        .post(url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPACTION", &format!("\"{service}#{action}\""))
        .send(env.as_bytes())
        .map_err(|e| format!("didn't respond ({e})"))?;
    let status = res.status().as_u16();
    let xml = res.body_mut().read_to_string().unwrap_or_default();
    if status >= 400 || xml.contains("Fault>") {
        let code: u32 = tag(&xml, "errorCode").and_then(|c| c.parse().ok()).unwrap_or(status as u32);
        let desc = tag(&xml, "errorDescription").or_else(|| tag(&xml, "faultstring")).unwrap_or_else(|| format!("HTTP {status}"));
        return Err(match code {
            714 | 715 => "can't play this file type".into(),
            716 => "couldn't reach the song on this PC (firewall?)".into(),
            701 => "isn't ready (try again)".into(),
            _ => desc,
        });
    }
    let Some((_, inner)) = blocks(&xml, &format!("{action}Response")).into_iter().next() else { return Ok(vec![]) };
    let mut out = Vec::new();
    for name in ["CurrentTransportState", "RelTime", "TrackDuration", "CurrentVolume", "CurrentMute", "AbsTime"] {
        if let Some(v) = tag(&inner, name) {
            out.push((name.to_owned(), v));
        }
    }
    Ok(out)
}

pub fn parse_time(s: &str) -> f64 {
    let mut p = s.trim().split(':');
    let (Some(h), Some(m), Some(sec)) = (p.next(), p.next(), p.next()) else { return 0.0 };
    h.parse::<f64>().unwrap_or(0.0) * 3600.0 + m.parse::<f64>().unwrap_or(0.0) * 60.0 + sec.parse::<f64>().unwrap_or(0.0)
}

pub fn fmt_time(sec: f64) -> String {
    let t = sec.max(0.0);
    format!("{}:{:02}:{:02}", (t / 3600.0) as u64, ((t % 3600.0) / 60.0) as u64, (t % 60.0) as u64)
}

pub struct Didl<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: Option<&'a str>,
    pub art: Option<&'a str>,
    pub url: &'a str,
    pub mime: &'a str,
    pub duration: f64,
}

pub fn didl(d: &Didl) -> String {
    let pn = if d.mime == "audio/mpeg" { "DLNA.ORG_PN=MP3;" } else { "" };
    let proto = format!("http-get:*:{}:{pn}DLNA.ORG_OP=01;DLNA.ORG_CI=0;DLNA.ORG_FLAGS=01700000000000000000000000000000", d.mime);
    let mut attrs = format!("protocolInfo=\"{}\"", escape(&proto));
    if d.duration > 0.0 {
        attrs.push_str(&format!(" duration=\"{}.000\"", fmt_time(d.duration)));
    }
    let mut s = String::from("<DIDL-Lite xmlns=\"urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:upnp=\"urn:schemas-upnp-org:metadata-1-0/upnp/\">");
    s.push_str(&format!("<item id=\"{}\" parentID=\"0\" restricted=\"1\"><dc:title>{}</dc:title>", escape(d.id), escape(d.title)));
    if !d.artist.is_empty() {
        s.push_str(&format!("<dc:creator>{0}</dc:creator><upnp:artist>{0}</upnp:artist>", escape(d.artist)));
    }
    if let Some(a) = d.album {
        s.push_str(&format!("<upnp:album>{}</upnp:album>", escape(a)));
    }
    if let Some(a) = d.art {
        s.push_str(&format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", escape(a)));
    }
    s.push_str(&format!("<upnp:class>object.item.audioItem.musicTrack</upnp:class><res {attrs}>{}</res></item></DIDL-Lite>", escape(d.url)));
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device>
<friendlyName>Living Room &amp; Co</friendlyName><manufacturer>Yamaha Corporation</manufacturer><modelName>RX-V685</modelName>
<UDN>uuid:abc</UDN><serviceList>
<service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/RC/control</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>AVT/control</controlURL></service>
</serviceList></device><yamaha:X_device><yamaha:X_URLBase>http://192.168.1.5:80/</yamaha:X_URLBase><yamaha:X_yxcControlURL>/YamahaExtendedControl/v1/</yamaha:X_yxcControlURL></yamaha:X_device></root>"#;

    #[test]
    fn parses_a_receiver() {
        let r = parse_description(DESC, "http://192.168.1.5:49154/MediaRenderer/desc.xml").unwrap();
        assert_eq!(r.name, "Living Room & Co");
        assert_eq!(r.av, "http://192.168.1.5:49154/MediaRenderer/AVT/control");
        assert_eq!(r.rc.as_deref(), Some("http://192.168.1.5:49154/RC/control"));
        assert_eq!(r.yxc.as_deref(), Some("http://192.168.1.5:80/YamahaExtendedControl/v1/"));
    }

    #[test]
    fn times_and_xml() {
        assert_eq!(parse_time("0:03:25.500"), 205.5);
        assert_eq!(fmt_time(3725.0), "1:02:05");
        assert_eq!(unescape("a &lt;b&gt; &#65;&#x42; &bogus"), "a <b> AB &bogus");
        assert!(didl(&Didl { id: "1", title: "A & B", artist: "X", album: None, art: None, url: "http://h/m/1.flac", mime: "audio/flac", duration: 61.0 }).contains("A &amp; B"));
    }
}
