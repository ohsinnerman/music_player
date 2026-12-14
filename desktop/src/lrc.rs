//! LRC lyrics ("[01:23.45]line") from .lrc files and LYRICS tags.

use crate::model::{LyricLine, Lyrics};

/// Synced when the text has timestamps, otherwise plain. `None` for empty text.
pub fn parse(text: &str) -> Option<Lyrics> {
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut offset_ms = 0.0;
    let mut plain = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut stamps = Vec::new();
        while let Some(stripped) = rest.strip_prefix('[') {
            let Some(end) = stripped.find(']') else { break };
            let tag = &stripped[..end];
            rest = stripped[end + 1..].trim_start();
            if let Some(ms) = stamp(tag) {
                stamps.push(ms);
            } else if let Some(v) = tag.strip_prefix("offset:") {
                offset_ms = v.trim().parse::<f64>().unwrap_or(0.0);
            }
        }
        if stamps.is_empty() {
            if !raw.trim().starts_with('[') {
                plain.push(raw.trim_end().to_owned());
            }
            continue;
        }
        for ms in stamps {
            lines.push(LyricLine { time_ms: (ms - offset_ms).max(0.0), text: rest.trim().to_owned() });
        }
    }
    if !lines.is_empty() {
        lines.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms));
        let plain = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
        return Some(Lyrics { synced: Some(lines), plain: Some(plain), instrumental: false });
    }
    let p = plain.join("\n").trim().to_owned();
    (!p.is_empty()).then(|| Lyrics { synced: None, plain: Some(p), instrumental: false })
}

/// "mm:ss", "mm:ss.xx", "mm:ss:xx" → milliseconds.
fn stamp(tag: &str) -> Option<f64> {
    let (m, s) = tag.split_once(':')?;
    let m: f64 = m.trim().parse().ok()?;
    let s = s.replacen(':', ".", 1);
    let s: f64 = s.trim().parse().ok()?;
    (s < 60.0 && m >= 0.0).then_some((m * 60.0 + s) * 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synced_and_multi_stamp() {
        let l = parse("[ar:X]\n[00:01.50]Hello\n[00:03.00][00:10.00]Chorus\n").unwrap();
        let s = l.synced.unwrap();
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].time_ms, 1500.0);
        assert_eq!(s[2].text, "Chorus");
    }

    #[test]
    fn plain_text() {
        let l = parse("line one\nline two").unwrap();
        assert!(l.synced.is_none());
        assert_eq!(l.plain.unwrap(), "line one\nline two");
        assert!(parse("  \n").is_none());
    }
}
