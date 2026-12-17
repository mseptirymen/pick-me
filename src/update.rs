//! Checking GitHub releases and installing them safely.
//!
//! Network access shells out to curl and tar with fixed argument vectors (never a shell), and
//! everything downloaded is validated before the installed binary is replaced.

pub const API_LATEST: &str = "https://api.github.com/repos/mseptirymen/pick-me/releases/latest";
pub const BASE_URL: &str = "https://github.com/mseptirymen/pick-me";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// Plain `MAJOR.MINOR.PATCH`, no leading `v`.
    pub version: String,
    /// Display date (already formatted by `format_release_date`).
    pub date: String,
    pub notes: String,
}

struct ReleasePayload {
    tag: String,
    published_at: String,
    notes: String,
}

pub fn release_version(tag: &str) -> Result<String, String> {
    let version = tag.strip_prefix('v').ok_or_else(|| "not a version tag".to_owned())?;
    if !valid_version(version) {
        return Err("release tag is not a platform version".into());
    }
    Ok(version.to_owned())
}

fn valid_version(version: &str) -> bool {
    let mut parts = version.split('.');
    let (Some(a), Some(b), Some(c), None) = (parts.next(), parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    [a, b, c].iter().all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
        && [a, b, c].iter().all(|part| part.parse::<u64>().is_ok())
}

fn parse_version(version: &str) -> Option<(u64, u64, u64)> {
    if !valid_version(version) {
        return None;
    }
    let mut parts = version.split('.');
    Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?))
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(latest), Some(current)) => latest > current,
        _ => false,
    }
}

pub fn format_release_date(published_at: &str) -> String {
    let bytes = published_at.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return published_at.to_owned();
    }
    let (Some(year), Some(month), Some(day)) = (
        published_at.get(0..4).and_then(|s| s.parse::<u32>().ok()),
        published_at.get(5..7).and_then(|s| s.parse::<u32>().ok()),
        published_at.get(8..10).and_then(|s| s.parse::<u32>().ok()),
    ) else {
        return published_at.to_owned();
    };
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    match MONTHS.get(month.wrapping_sub(1) as usize) {
        Some(name) if (1..=31).contains(&day) => format!("{name} {day}, {year}"),
        _ => published_at.to_owned(),
    }
}

pub fn target_triple_for_arch(arch: &str) -> Result<&'static str, String> {
    match arch {
        "x86_64" => Ok("x86_64-unknown-linux-gnu"),
        "aarch64" => Ok("aarch64-unknown-linux-gnu"),
        _ => Err(format!("No prebuilt Pick Me binary for this architecture ({arch}).")),
    }
}

pub fn host_target() -> Result<&'static str, String> {
    if !cfg!(target_os = "linux") {
        return Err("In-app updates are only available on Linux.".into());
    }
    target_triple_for_arch(std::env::consts::ARCH)
}

pub fn asset_stem(version: &str, target: &str) -> Result<String, String> {
    if !valid_version(version) {
        return Err("release version is not valid".into());
    }
    Ok(format!("pick-me-{version}-{target}"))
}

pub fn parse_sha256sums(text: &str, filename: &str) -> Result<[u8; 32], String> {
    let mut found = None;
    for line in text.lines() {
        let line = line.trim_end();
        if line.is_empty() {
            continue;
        }
        let Some((hash, name)) = line.split_once("  ") else { continue };
        if name != filename {
            continue;
        }
        if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("release checksum file is malformed".into());
        }
        if found.is_some() {
            return Err("release checksum file lists the asset twice".into());
        }
        found = Some(parse_hex(hash)?);
    }
    found.ok_or_else(|| "release checksum does not list the expected asset".into())
}

fn parse_hex(hash: &str) -> Result<[u8; 32], String> {
    let bytes = hash.as_bytes();
    let mut out = [0u8; 32];
    for i in 0..32 {
        let hi = (bytes[i * 2] as char).to_digit(16).ok_or("bad hex")?;
        let lo = (bytes[i * 2 + 1] as char).to_digit(16).ok_or("bad hex")?;
        out[i] = (hi * 16 + lo) as u8;
    }
    Ok(out)
}

pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
        0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
        0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
        0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut message = data.to_vec();
    message.push(0x80);
    while message.len() % 64 != 56 {
        message.push(0);
    }
    message.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in message.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }
    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(src: &'a str) -> Self {
        Self { bytes: src.as_bytes(), pos: 0 }
    }

    fn skip_ws(&mut self) {
        while matches!(self.bytes.get(self.pos), Some(b' ' | b'\n' | b'\r' | b'\t')) {
            self.pos += 1;
        }
    }

    fn eat(&mut self, expected: u8) -> bool {
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&expected) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        self.skip_ws();
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err("expected JSON string".into());
        }
        self.pos += 1;
        let mut out = String::new();
        while let Some(&byte) = self.bytes.get(self.pos) {
            self.pos += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let esc = *self.bytes.get(self.pos).ok_or("unterminated escape")?;
                    self.pos += 1;
                    match esc {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{8}'),
                        b'f' => out.push('\u{c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let code = self.parse_hex4()?;
                            let ch = if (0xD800..=0xDBFF).contains(&code) {
                                if self.bytes.get(self.pos) != Some(&b'\\')
                                    || self.bytes.get(self.pos + 1) != Some(&b'u')
                                {
                                    return Err("invalid unicode surrogate".into());
                                }
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("invalid unicode surrogate".into());
                                }
                                char::from_u32(0x10000 + (((code - 0xD800) << 10) | (low - 0xDC00)))
                                    .ok_or("invalid unicode scalar")?
                            } else {
                                char::from_u32(code).ok_or("invalid unicode scalar")?
                            };
                            out.push(ch);
                        }
                        _ => return Err("unknown JSON escape".into()),
                    }
                }
                byte if byte < 0x20 => return Err("control character in JSON string".into()),
                byte if byte < 0x80 => out.push(byte as char),
                _ => {
                    // Decode a UTF-8 sequence starting at pos - 1.
                    let start = self.pos - 1;
                    let width = match byte {
                        0xC0..=0xDF => 2,
                        0xE0..=0xEF => 3,
                        0xF0..=0xF7 => 4,
                        _ => return Err("invalid UTF-8 in JSON".into()),
                    };
                    let end = start + width;
                    let slice = self.bytes.get(start..end).ok_or("truncated UTF-8 in JSON")?;
                    let text = std::str::from_utf8(slice).map_err(|_| "invalid UTF-8 in JSON")?;
                    out.push_str(text);
                    self.pos = end;
                }
            }
        }
        Err("unterminated JSON string".into())
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        let slice = self.bytes.get(self.pos..self.pos + 4).ok_or("truncated unicode escape")?;
        let text = std::str::from_utf8(slice).map_err(|_| "bad unicode escape")?;
        self.pos += 4;
        u32::from_str_radix(text, 16).map_err(|_| "bad unicode escape".into())
    }

    fn skip_value(&mut self) -> Result<(), String> {
        self.skip_ws();
        match self.bytes.get(self.pos) {
            Some(b'"') => {
                self.parse_string()?;
            }
            Some(b'{') => {
                self.pos += 1;
                self.skip_ws();
                if self.eat(b'}') {
                    return Ok(());
                }
                loop {
                    self.parse_string()?;
                    if !self.eat(b':') {
                        return Err("expected ':'".into());
                    }
                    self.skip_value()?;
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b'}') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err("expected ',' or '}'".into()),
                    }
                }
            }
            Some(b'[') => {
                self.pos += 1;
                self.skip_ws();
                if self.eat(b']') {
                    return Ok(());
                }
                loop {
                    self.skip_value()?;
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(b',') => self.pos += 1,
                        Some(b']') => {
                            self.pos += 1;
                            return Ok(());
                        }
                        _ => return Err("expected ',' or ']'".into()),
                    }
                }
            }
            Some(_) => {
                let start = self.pos;
                while let Some(&b) = self.bytes.get(self.pos) {
                    if matches!(b, b',' | b'}' | b']' | b' ' | b'\n' | b'\r' | b'\t') {
                        break;
                    }
                    self.pos += 1;
                }
                if self.pos == start {
                    return Err("expected JSON value".into());
                }
            }
            None => return Err("unexpected end of JSON".into()),
        }
        Ok(())
    }
}

fn parse_release_json(json: &str) -> Result<ReleasePayload, String> {
    let mut parser = JsonParser::new(json);
    if !parser.eat(b'{') {
        return Err("release response is not an object".into());
    }
    let mut tag = None;
    let mut published_at = None;
    let mut notes = None;
    parser.skip_ws();
    if !parser.eat(b'}') {
        loop {
            let key = parser.parse_string()?;
            if !parser.eat(b':') {
                return Err("expected ':'".into());
            }
            parser.skip_ws();
            match key.as_str() {
                "tag_name" | "published_at" => {
                    let value = parser.parse_string()?;
                    if key == "tag_name" {
                        tag = Some(value);
                    } else {
                        published_at = Some(value);
                    }
                }
                "body" => {
                    parser.skip_ws();
                    if parser.bytes.get(parser.pos) == Some(&b'n') {
                        parser.skip_value()?;
                        notes = Some(String::new());
                    } else {
                        notes = Some(parser.parse_string()?);
                    }
                }
                _ => parser.skip_value()?,
            }
            parser.skip_ws();
            match parser.bytes.get(parser.pos) {
                Some(b',') => parser.pos += 1,
                Some(b'}') => {
                    parser.pos += 1;
                    break;
                }
                _ => return Err("expected ',' or '}' in release response".into()),
            }
        }
    }
    Ok(ReleasePayload {
        tag: tag.ok_or("release has no tag_name")?,
        published_at: published_at.ok_or("release has no published_at")?,
        notes: notes.unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_tags_must_be_plain_semver() {
        assert_eq!(release_version("v0.4.0"), Ok("0.4.0".to_owned()));
        assert_eq!(release_version("v10.20.30"), Ok("10.20.30".to_owned()));
        for bad in ["0.4.0", "v0.4.0-rc1", "v0.4", "v1.2.3/x", "v../../x", "v-1.2.3", "v1.2.3;rm"] {
            assert!(release_version(bad).is_err(), "must reject {bad:?}");
        }
    }

    #[test]
    fn newer_versions_compare_numerically() {
        assert!(is_newer("0.4.0", "0.3.0"));
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.4.0", "0.4.0"));
        assert!(!is_newer("0.3.0", "0.4.0"));
        assert!(!is_newer("bogus", "0.4.0"));
    }

    #[test]
    fn release_dates_are_formatted_from_iso_and_passthrough_when_unreadable() {
        assert_eq!(format_release_date("2026-12-17T10:00:00Z"), "Dec 17, 2026");
        assert_eq!(format_release_date("2026-01-05T00:00:00Z"), "Jan 5, 2026");
        assert_eq!(format_release_date("not-a-date"), "not-a-date");
    }

    #[test]
    fn sha256_matches_standard_vectors() {
        assert_eq!(
            hex(&sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(&sha256(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
    }

    #[test]
    fn checksum_lookup_requires_the_exact_asset_line() {
        let digest = hex(&sha256(b"payload"));
        let sums = format!("{digest}  pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz\n\
                            aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  other.tar.gz\n");
        assert_eq!(
            parse_sha256sums(&sums, "pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz"),
            Ok(sha256(b"payload"))
        );
        assert!(parse_sha256sums(&sums, "missing.tar.gz").is_err());
        let malformed = "zzzz  pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz\n";
        assert!(parse_sha256sums(malformed, "pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz").is_err());
        let duplicate = format!(
            "{digest}  pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz\n\
             {digest}  pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz\n"
        );
        assert!(parse_sha256sums(&duplicate, "pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz").is_err());
    }

    #[test]
    fn targets_and_asset_names_follow_the_installer() {
        assert_eq!(target_triple_for_arch("x86_64"), Ok("x86_64-unknown-linux-gnu"));
        assert_eq!(target_triple_for_arch("aarch64"), Ok("aarch64-unknown-linux-gnu"));
        assert!(target_triple_for_arch("riscv64").is_err());
        assert_eq!(
            asset_stem("0.4.0", "x86_64-unknown-linux-gnu").unwrap(),
            "pick-me-0.4.0-x86_64-unknown-linux-gnu"
        );
        assert!(asset_stem("../../x", "x86_64-unknown-linux-gnu").is_err());
    }

    #[test]
    fn release_json_is_parsed_from_top_level_fields_only() {
        let json = r###"{
            "url": "https://api.github.com/repos/mseptirymen/pick-me/releases/1",
            "assets": [{"name": "untrusted"}],
            "tag_name": "v0.4.0",
            "draft": false,
            "published_at": "2026-12-17T10:00:00Z",
            "body": "## New\n- Faster \"picks\" and \\ paths\n- \u0022quoted\u0022"
        }"###;
        let payload = parse_release_json(json).expect("valid release");
        assert_eq!(payload.tag, "v0.4.0");
        assert_eq!(payload.published_at, "2026-12-17T10:00:00Z");
        assert_eq!(payload.notes, "## New\n- Faster \"picks\" and \\ paths\n- \"quoted\"");
        let null_body = r#"{"tag_name":"v0.4.0","published_at":"2026-01-01T00:00:00Z","body":null}"#;
        assert_eq!(parse_release_json(null_body).unwrap().notes, "");
        // A key-looking string nested inside another value must not replace the top-level field.
        let tricky = r#"{"name":"\"tag_name\":\"v9.9.9\"","tag_name":"v0.4.0","published_at":"2026-01-01T00:00:00Z","body":""}"#;
        assert_eq!(parse_release_json(tricky).unwrap().tag, "v0.4.0");
        assert!(parse_release_json(r#"{"tag_name":"v0.4.0"}"#).is_err());
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
}
