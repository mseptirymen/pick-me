//! Checking GitHub releases and installing them safely.
//!
//! Network access shells out to curl and tar with fixed argument vectors (never a shell), and
//! everything downloaded is validated before the installed binary is replaced.

use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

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

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking { manual: bool },
    UpToDate,
    Available(Release),
    Downloading(Release),
    Installing(Release),
    Restarting(Release),
    Failed { message: String, manual: bool, release: Option<Release> },
}

impl UpdateState {
    pub fn is_busy(&self) -> bool {
        matches!(self, Self::Checking { .. } | Self::Downloading(_) | Self::Installing(_) | Self::Restarting(_))
    }

    pub fn is_installing(&self) -> bool {
        matches!(self, Self::Downloading(_) | Self::Installing(_) | Self::Restarting(_))
    }

    pub fn release(&self) -> Option<&Release> {
        match self {
            Self::Available(release)
            | Self::Downloading(release)
            | Self::Installing(release)
            | Self::Restarting(release) => Some(release),
            Self::Failed { release: Some(release), .. } => Some(release),
            _ => None,
        }
    }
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
        let references_expected = line
            .split_whitespace()
            .any(|token| token == filename || token.strip_prefix('*') == Some(filename));
        if !references_expected {
            continue;
        }
        let Some((hash, name)) = line.split_once("  ") else {
            return Err("release checksum line for the expected asset is malformed".into());
        };
        if name != filename {
            return Err("release checksum line for the expected asset is malformed".into());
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
        self.skip_value_at(0)
    }

    fn skip_value_at(&mut self, depth: usize) -> Result<(), String> {
        if depth > 32 {
            return Err("JSON nesting is too deep".into());
        }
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
                    self.skip_value_at(depth + 1)?;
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
                    self.skip_value_at(depth + 1)?;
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
                let token = std::str::from_utf8(&self.bytes[start..self.pos]).map_err(|_| "invalid JSON value")?;
                if !matches!(token, "true" | "false" | "null") && !valid_json_number(token) {
                    return Err("invalid JSON value".into());
                }
            }
            None => return Err("unexpected end of JSON".into()),
        }
        Ok(())
    }
}

fn valid_json_number(token: &str) -> bool {
    let bytes = token.as_bytes();
    if bytes.is_empty() {
        return false;
    }
    let mut i = 0;
    if bytes[i] == b'-' {
        i += 1;
        if i == bytes.len() {
            return false;
        }
    }
    if bytes[i] == b'0' {
        i += 1;
        if i < bytes.len() && bytes[i].is_ascii_digit() {
            return false;
        }
    } else if (b'1'..=b'9').contains(&bytes[i]) {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return false;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    if i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
        i += 1;
        if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return false;
        }
    }
    i == bytes.len()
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
                Some(b'}') => break,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveKind {
    File,
    Directory,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ArchiveEntry {
    pub name: String,
    pub kind: ArchiveKind,
}

pub trait Tools {
    fn fetch_text(&self, url: &str) -> Result<String, String>;
    fn download(&self, url: &str, dest: &Path) -> Result<(), String>;
    fn archive_entries(&self, archive: &Path) -> Result<Vec<ArchiveEntry>, String>;
    fn extract(&self, archive: &Path, dest: &Path) -> Result<(), String>;
}

pub struct SystemTools {
    #[cfg(debug_assertions)]
    mock_dir: Option<PathBuf>,
}

impl SystemTools {
    pub fn new() -> Self {
        Self {
            #[cfg(debug_assertions)]
            mock_dir: std::env::var_os("PICK_ME_MOCK_UPDATE_DIR")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
        }
    }

    #[cfg(debug_assertions)]
    #[allow(dead_code)]
    pub fn mock(dir: PathBuf) -> Self {
        Self { mock_dir: Some(dir) }
    }
}

#[cfg(debug_assertions)]
fn mock_source(dir: &Path, url: &str) -> Result<PathBuf, String> {
    if url == API_LATEST {
        return Ok(dir.join("latest.json"));
    }
    let file = url.rsplit('/').next().unwrap_or("");
    if file.is_empty() || file == "." || file == ".." || file.contains('\\') {
        return Err("invalid mock update path".into());
    }
    Ok(dir.join(file))
}

const CURL_ARGS: [&str; 9] = [
    "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "10", "--max-time", "120",
];

fn run(program: &str, args: &[String]) -> Result<Vec<u8>, String> {
    let output = std::process::Command::new(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    if !output.status.success() {
        return Err(format!("{program} failed ({}): {}", output.status, String::from_utf8_lossy(&output.stderr).trim()));
    }
    Ok(output.stdout)
}

fn curl_text_args(url: &str) -> Vec<String> {
    let mut args: Vec<String> = CURL_ARGS.iter().map(|s| (*s).to_owned()).collect();
    args.extend(["--max-filesize".into(), "2097152".into(), url.to_owned()]);
    args
}

fn curl_download_args(url: &str, dest: &Path) -> Vec<String> {
    let mut args: Vec<String> = CURL_ARGS.iter().map(|s| (*s).to_owned()).collect();
    args.extend([
        "--max-filesize".into(),
        "104857600".into(),
        "-o".into(),
        dest.to_string_lossy().into_owned(),
        url.to_owned(),
    ]);
    args
}

fn tar_list_args(archive: &Path) -> Vec<String> {
    vec!["tar".into(), "-tzf".into(), archive.to_string_lossy().into_owned()]
}

fn tar_verbose_args(archive: &Path) -> Vec<String> {
    vec!["tar".into(), "-tvzf".into(), archive.to_string_lossy().into_owned()]
}

fn tar_extract_args(archive: &Path, dest: &Path) -> Vec<String> {
    vec![
        "tar".into(),
        "--no-same-owner".into(),
        "--no-same-permissions".into(),
        "-xzf".into(),
        archive.to_string_lossy().into_owned(),
        "-C".into(),
        dest.to_string_lossy().into_owned(),
    ]
}

impl Tools for SystemTools {
    fn fetch_text(&self, url: &str) -> Result<String, String> {
        #[cfg(debug_assertions)]
        if let Some(dir) = &self.mock_dir {
            let path = mock_source(dir, url)?;
            return std::fs::read_to_string(&path).map_err(|err| format!("{}: {err}", path.display()));
        }
        let bytes = run("curl", &curl_text_args(url))?;
        String::from_utf8(bytes).map_err(|_| "release response is not UTF-8".into())
    }

    fn download(&self, url: &str, dest: &Path) -> Result<(), String> {
        #[cfg(debug_assertions)]
        if let Some(dir) = &self.mock_dir {
            let source = mock_source(dir, url)?;
            std::fs::copy(&source, dest).map_err(|err| format!("{}: {err}", source.display()))?;
            return Ok(());
        }
        run("curl", &curl_download_args(url, dest))?;
        Ok(())
    }

    fn archive_entries(&self, archive: &Path) -> Result<Vec<ArchiveEntry>, String> {
        let names = run("tar", &tar_list_args(archive)[1..])?;
        let verbose = run("tar", &tar_verbose_args(archive)[1..])?;
        let names = String::from_utf8_lossy(&names);
        let verbose = String::from_utf8_lossy(&verbose);
        let names: Vec<&str> = names.lines().filter(|line| !line.is_empty()).collect();
        let verbose: Vec<&str> = verbose.lines().filter(|line| !line.is_empty()).collect();
        if names.len() != verbose.len() {
            return Err("tar listed inconsistent archive entries".into());
        }
        let mut entries = Vec::with_capacity(names.len());
        for (name, line) in names.into_iter().zip(verbose) {
            let kind = match line.as_bytes().first().copied() {
                Some(b'd') => ArchiveKind::Directory,
                Some(b'-') => ArchiveKind::File,
                _ => ArchiveKind::Other,
            };
            entries.push(ArchiveEntry { name: name.to_owned(), kind });
        }
        Ok(entries)
    }

    fn extract(&self, archive: &Path, dest: &Path) -> Result<(), String> {
        run("tar", &tar_extract_args(archive, dest)[1..])?;
        Ok(())
    }
}

fn tarball_url(version: &str, target: &str, stem: &str) -> Result<String, String> {
    if !valid_version(version) {
        return Err("release version is not valid".into());
    }
    let _ = asset_stem(version, target)?;
    Ok(format!("{BASE_URL}/releases/download/v{version}/{stem}.tar.gz"))
}

fn sums_url(version: &str) -> String {
    format!("{BASE_URL}/releases/download/v{version}/SHA256SUMS")
}

const RESTART_ENV: &str = "PICK_ME_RESTART_AFTER";

/// Start the newly installed executable with no arguments, passing the old process's PID so the
/// new process waits for the single-instance socket and overlays to be released first.
pub fn spawn_restart(exe: &Path) -> Result<(), String> {
    let mut command = std::process::Command::new(exe);
    command
        .env(RESTART_ENV, std::process::id().to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Ok(dir) = std::env::current_dir() {
        command.current_dir(dir);
    }
    command.spawn().map(drop).map_err(|err| format!("Could not restart Pick Me: {err}"))
}

/// A restarted process waits here until the old process has exited, so the single-instance socket
/// and tray are free before startup.
pub fn wait_for_restart_previous() {
    let Some(previous) = std::env::var_os(RESTART_ENV)
        .and_then(|value| value.to_str().and_then(|text| text.parse::<u32>().ok()))
    else {
        return;
    };
    let proc_root = Path::new("/proc");
    wait_for_process(proc_root, previous, Duration::from_secs(30));
}

fn wait_for_process(proc_root: &Path, pid: u32, timeout: Duration) {
    if pid == std::process::id() {
        return;
    }
    let path = proc_root.join(pid.to_string());
    let deadline = Instant::now() + timeout;
    while path.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
}

pub fn check_latest(tools: &dyn Tools) -> Result<Option<Release>, String> {
    let json = tools.fetch_text(API_LATEST).map_err(|err| {
        eprintln!("pick-me: update check failed: {err}");
        "Could not check for updates.".to_owned()
    })?;
    let payload = parse_release_json(&json).map_err(|err| {
        eprintln!("pick-me: update response invalid: {err}");
        "Could not read the latest release.".to_owned()
    })?;
    let version = release_version(&payload.tag).map_err(|err| {
        eprintln!("pick-me: update tag invalid: {err}");
        "The latest release has an unsupported version tag.".to_owned()
    })?;
    if !is_newer(&version, env!("PICK_ME_VERSION")) {
        return Ok(None);
    }
    Ok(Some(Release {
        version,
        date: format_release_date(&payload.published_at),
        notes: payload.notes,
    }))
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(parent: &Path) -> Result<Self, String> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = parent.join(format!("pick-me-update-{}-{nanos}", std::process::id()));
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&path).map_err(|e| format!("Could not create a temporary directory: {e}"))?;
        Ok(Self(path))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn validate_archive_entries(entries: &[ArchiveEntry], stem: &str) -> Result<(), String> {
    let dir = format!("{stem}/");
    let binary = format!("{stem}/pick-me");
    let license = format!("{stem}/LICENSE");
    let mut seen = std::collections::HashSet::new();
    let mut has_binary = false;
    for entry in entries {
        if !matches!(entry.kind, ArchiveKind::File | ArchiveKind::Directory) {
            return Err("The update archive contains an unexpected entry.".into());
        }
        let expected_kind = if entry.name == dir {
            ArchiveKind::Directory
        } else if entry.name == binary || entry.name == license {
            ArchiveKind::File
        } else {
            return Err("The update archive contains unexpected files.".into());
        };
        if entry.kind != expected_kind {
            return Err("The update archive has an unexpected member type.".into());
        }
        if !seen.insert(entry.name.clone()) {
            return Err("The update archive lists a member twice.".into());
        }
        if entry.name == binary {
            has_binary = true;
        }
    }
    if !has_binary {
        return Err("The update archive does not contain pick-me.".into());
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstallPhase {
    Downloading,
    Installing,
}

#[allow(dead_code)]
pub fn install(release: &Release, tools: &dyn Tools, exe: &Path, data_home: &Path) -> Result<(), String> {
    install_with(release, tools, exe, data_home, &std::env::temp_dir(), &mut |_| {})
}

pub fn install_with(
    release: &Release,
    tools: &dyn Tools,
    exe: &Path,
    data_home: &Path,
    temp_root: &Path,
    on_phase: &mut dyn FnMut(InstallPhase),
) -> Result<(), String> {
    let target = host_target()?;
    let stem = asset_stem(&release.version, target)?;
    let archive_url = tarball_url(&release.version, target, &stem)?;
    let sums_url = sums_url(&release.version);
    let temp = TempDir::new(temp_root)?;

    on_phase(InstallPhase::Downloading);
    let archive_path = temp.path().join(format!("{stem}.tar.gz"));
    let sums_path = temp.path().join("SHA256SUMS");
    tools
        .download(&archive_url, &archive_path)
        .map_err(|err| {
            eprintln!("pick-me: update download failed: {err}");
            "Could not download the update.".to_owned()
        })?;
    tools.download(&sums_url, &sums_path).map_err(|err| {
        eprintln!("pick-me: checksum download failed: {err}");
        "Could not download the update checksums.".to_owned()
    })?;

    let archive = std::fs::read(&archive_path).map_err(|e| format!("Could not read the downloaded update: {e}"))?;
    let sums = std::fs::read_to_string(&sums_path).map_err(|e| format!("Could not read the downloaded checksums: {e}"))?;
    let expected = parse_sha256sums(&sums, &format!("{stem}.tar.gz"))?;
    if sha256(&archive) != expected {
        return Err("The update download failed its checksum check.".into());
    }

    on_phase(InstallPhase::Installing);
    let entries = tools.archive_entries(&archive_path).map_err(|err| {
        eprintln!("pick-me: archive listing failed: {err}");
        "Could not inspect the update archive.".to_owned()
    })?;
    validate_archive_entries(&entries, &stem)?;
    tools.extract(&archive_path, temp.path()).map_err(|err| {
        eprintln!("pick-me: archive extract failed: {err}");
        "Could not unpack the update archive.".to_owned()
    })?;
    let extracted = temp.path().join(&stem).join("pick-me");
    let metadata = std::fs::symlink_metadata(&extracted)
        .map_err(|_| "The update archive does not contain pick-me.".to_owned())?;
    if !metadata.file_type().is_file() {
        return Err("The update archive's pick-me is not a regular file.".into());
    }
    let canonical_temp = std::fs::canonicalize(temp.path())
        .map_err(|e| format!("Could not resolve the temporary directory: {e}"))?;
    let canonical_binary = std::fs::canonicalize(&extracted)
        .map_err(|e| format!("Could not resolve the unpacked binary: {e}"))?;
    if !canonical_binary.starts_with(&canonical_temp) {
        return Err("The update archive escapes its temporary directory.".into());
    }

    let parent = exe.parent().ok_or_else(|| "Could not find the install directory.".to_owned())?;
    let staging = parent.join(format!(".pick-me.new.{}", std::process::id()));
    let result = (|| -> Result<(), String> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o755);
        }
        let mut out = options
            .open(&staging)
            .map_err(|e| format!("Could not write the new binary in {}: {e}", parent.display()))?;
        let mut input = std::fs::File::open(&extracted).map_err(|e| format!("Could not open the unpacked binary: {e}"))?;
        std::io::copy(&mut input, &mut out).map_err(|e| format!("Could not write the new binary: {e}"))?;
        let _ = out.sync_all();
        drop(out);
        crate::desktop::install(exe, data_home)
            .map_err(|e| format!("Could not refresh the desktop entry: {e}"))?;
        std::fs::rename(&staging, exe).map_err(|e| format!("Could not replace {}: {e}", exe.display()))
    })();
    if let Err(err) = result {
        let _ = std::fs::remove_file(&staging);
        return Err(err);
    }
    Ok(())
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
        let single_space = format!("{digest} pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz\n");
        assert!(parse_sha256sums(&single_space, "pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz").is_err());
        let malformed_duplicate = format!(
            "{digest}  pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz\n\
             {digest} pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz\n"
        );
        assert!(parse_sha256sums(&malformed_duplicate, "pick-me-0.4.0-x86_64-unknown-linux-gnu.tar.gz").is_err());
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
        let malformed_primitive = r#"{"draft":nullx,"tag_name":"v0.4.0","published_at":"2026-01-01T00:00:00Z","body":""}"#;
        assert!(parse_release_json(malformed_primitive).is_err());
        let deep = format!(
            "{{\"junk\":{}1{},\"tag_name\":\"v0.4.0\",\"published_at\":\"2026-01-01T00:00:00Z\",\"body\":\"\"}}",
            "[".repeat(40),
            "]".repeat(40)
        );
        assert!(parse_release_json(&deep).is_err());
    }

    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::path::Path;

    struct FakeTools {
        text: HashMap<String, String>,
        files: HashMap<String, Vec<u8>>,
        entries: Vec<ArchiveEntry>,
        binary: Vec<u8>,
        downloaded: RefCell<Vec<String>>,
    }

    impl FakeTools {
        fn new() -> Self {
            Self { text: HashMap::new(), files: HashMap::new(), entries: Vec::new(), binary: Vec::new(), downloaded: RefCell::new(Vec::new()) }
        }
        fn with_text(mut self, url: &str, text: &str) -> Self {
            self.text.insert(url.to_owned(), text.to_owned());
            self
        }
        fn with_file(mut self, url: &str, bytes: Vec<u8>) -> Self {
            self.files.insert(url.to_owned(), bytes);
            self
        }
        fn with_archive(mut self, entries: Vec<ArchiveEntry>, binary: &[u8]) -> Self {
            self.entries = entries;
            self.binary = binary.to_vec();
            self
        }
    }

    impl Tools for FakeTools {
        fn fetch_text(&self, url: &str) -> Result<String, String> {
            self.text.get(url).cloned().ok_or_else(|| format!("no fake text for {url}"))
        }
        fn download(&self, url: &str, dest: &Path) -> Result<(), String> {
            self.downloaded.borrow_mut().push(url.to_owned());
            let bytes = self.files.get(url).ok_or_else(|| format!("no fake file for {url}"))?;
            std::fs::write(dest, bytes).map_err(|e| e.to_string())
        }
        fn archive_entries(&self, _archive: &Path) -> Result<Vec<ArchiveEntry>, String> {
            Ok(self.entries.iter().map(|e| ArchiveEntry { name: e.name.clone(), kind: e.kind.clone() }).collect())
        }
        fn extract(&self, _archive: &Path, dest: &Path) -> Result<(), String> {
            for entry in &self.entries {
                let path = dest.join(entry.name.trim_end_matches('/'));
                match entry.kind {
                    ArchiveKind::Directory => std::fs::create_dir_all(&path).map_err(|e| e.to_string())?,
                    ArchiveKind::File if entry.name.ends_with("/pick-me") => {
                        if let Some(parent) = path.parent() {
                            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
                        }
                        std::fs::write(&path, &self.binary).map_err(|e| e.to_string())?;
                    }
                    _ => {}
                }
            }
            Ok(())
        }
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        std::env::temp_dir().join(format!("pick-me-update-{tag}-{}-{nanos}", std::process::id()))
    }

    #[test]
    fn check_latest_offers_only_a_newer_release() {
        let json = "{\"tag_name\":\"v999.0.0\",\"published_at\":\"2026-12-17T10:00:00Z\",\"body\":\"## New\\n- Faster\"}";
        let tools = FakeTools::new().with_text(API_LATEST, json);
        let release = check_latest(&tools).unwrap().expect("newer release");
        assert_eq!(release.version, "999.0.0");
        assert_eq!(release.date, "Dec 17, 2026");
        assert_eq!(release.notes, "## New\n- Faster");

        let old = FakeTools::new().with_text(API_LATEST, r#"{"tag_name":"v0.0.1","published_at":"2026-01-01T00:00:00Z","body":""}"#);
        assert_eq!(check_latest(&old), Ok(None));
        let bad = FakeTools::new().with_text(API_LATEST, r#"{"tag_name":"v../../x","published_at":"2026-01-01T00:00:00Z","body":""}"#);
        assert!(check_latest(&bad).is_err());
    }

    #[test]
    fn install_replaces_the_binary_after_verify_and_cleans_up() {
        let dir = temp_dir("install-ok");
        let bin_dir = dir.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let temp_root = dir.join("tmp");
        std::fs::create_dir_all(&temp_root).unwrap();
        let exe = bin_dir.join("pick-me");
        std::fs::write(&exe, b"old-binary").unwrap();
        let data_home = dir.join("data");
        let release = Release { version: "0.4.0".into(), date: "Dec 17, 2026".into(), notes: "notes".into() };
        let target = host_target().unwrap();
        let stem = asset_stem("0.4.0", target).unwrap();
        let tarball = b"fake-tarball".to_vec();
        let sums = format!(
            "{}  {stem}.tar.gz\naaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa  other.tar.gz\n",
            hex(&sha256(&tarball))
        );
        let tools = FakeTools::new()
            .with_file(&tarball_url(&release.version, target, &stem).unwrap(), tarball)
            .with_file(&sums_url(&release.version), sums.into_bytes())
            .with_archive(vec![
                ArchiveEntry { name: format!("{stem}/"), kind: ArchiveKind::Directory },
                ArchiveEntry { name: format!("{stem}/pick-me"), kind: ArchiveKind::File },
                ArchiveEntry { name: format!("{stem}/LICENSE"), kind: ArchiveKind::File },
            ], b"new-binary");
        let mut phases = Vec::new();
        install_with(&release, &tools, &exe, &data_home, &temp_root, &mut |p| phases.push(p)).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"new-binary");
        assert!(crate::desktop::entry_path(&data_home).exists());
        assert_eq!(phases, vec![InstallPhase::Downloading, InstallPhase::Installing]);
        let leftovers: Vec<_> = std::fs::read_dir(&bin_dir).unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != "pick-me")
            .collect();
        assert!(leftovers.is_empty(), "no staging leftovers: {leftovers:?}");
        let temp_leftovers: Vec<_> = std::fs::read_dir(&temp_root).unwrap().collect();
        assert!(temp_leftovers.is_empty(), "the temp dir is cleaned up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn install_fixture(dir: &Path, release: &Release, wrong_sum: bool, entries: Vec<ArchiveEntry>) -> (FakeTools, std::path::PathBuf, std::path::PathBuf) {
        let bin_dir = dir.join("bin");
        std::fs::create_dir_all(&bin_dir).unwrap();
        let temp_root = dir.join("tmp");
        std::fs::create_dir_all(&temp_root).unwrap();
        let exe = bin_dir.join("pick-me");
        std::fs::write(&exe, b"old-binary").unwrap();
        let data_home = dir.join("data");
        let target = host_target().unwrap();
        let stem = asset_stem(&release.version, target).unwrap();
        let tarball = b"fake-tarball".to_vec();
        let digest = if wrong_sum { "00".repeat(32) } else { hex(&sha256(&tarball)) };
        let sums = format!("{digest}  {stem}.tar.gz\n");
        let tools = FakeTools::new()
            .with_file(&tarball_url(&release.version, target, &stem).unwrap(), tarball)
            .with_file(&sums_url(&release.version), sums.into_bytes())
            .with_archive(entries, b"new-binary");
        (tools, exe, data_home)
    }

    #[test]
    fn a_bad_checksum_leaves_the_binary_untouched() {
        let dir = temp_dir("bad-sum");
        let temp_root = dir.join("tmp");
        let release = Release { version: "0.4.0".into(), date: "Dec 17, 2026".into(), notes: String::new() };
        let stem = asset_stem("0.4.0", host_target().unwrap()).unwrap();
        let entries = vec![
            ArchiveEntry { name: format!("{stem}/"), kind: ArchiveKind::Directory },
            ArchiveEntry { name: format!("{stem}/pick-me"), kind: ArchiveKind::File },
        ];
        let (tools, exe, data_home) = install_fixture(&dir, &release, true, entries);
        let err = install_with(&release, &tools, &exe, &data_home, &temp_root, &mut |_| {}).unwrap_err();
        assert!(err.contains("checksum"), "{err}");
        assert_eq!(std::fs::read(&exe).unwrap(), b"old-binary");
        assert!(!crate::desktop::entry_path(&data_home).exists());
        assert_eq!(std::fs::read_dir(&temp_root).unwrap().count(), 0, "temp cleaned up");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_unexpected_or_link_archive_member_is_rejected() {
        let dir = temp_dir("bad-archive");
        let temp_root = dir.join("tmp");
        let release = Release { version: "0.4.0".into(), date: "Dec 17, 2026".into(), notes: String::new() };
        let stem = asset_stem("0.4.0", host_target().unwrap()).unwrap();
        for entries in [
            vec![
                ArchiveEntry { name: format!("{stem}/"), kind: ArchiveKind::Directory },
                ArchiveEntry { name: format!("{stem}/pick-me"), kind: ArchiveKind::File },
                ArchiveEntry { name: format!("{stem}/../../escape"), kind: ArchiveKind::File },
            ],
            vec![
                ArchiveEntry { name: format!("{stem}/"), kind: ArchiveKind::Directory },
                ArchiveEntry { name: format!("{stem}/pick-me"), kind: ArchiveKind::Other },
            ],
        ] {
            let (tools, exe, data_home) = install_fixture(&dir, &release, false, entries);
            let err = install_with(&release, &tools, &exe, &data_home, &temp_root, &mut |_| {}).unwrap_err();
            assert!(err.contains("archive") || err.contains("unexpected"), "{err}");
            assert_eq!(std::fs::read(&exe).unwrap(), b"old-binary");
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_desktop_entry_failure_aborts_before_replacing_the_binary() {
        let dir = temp_dir("desktop-fail");
        let temp_root = dir.join("tmp");
        let release = Release { version: "0.4.0".into(), date: "Dec 17, 2026".into(), notes: String::new() };
        let stem = asset_stem("0.4.0", host_target().unwrap()).unwrap();
        let entries = vec![
            ArchiveEntry { name: format!("{stem}/"), kind: ArchiveKind::Directory },
            ArchiveEntry { name: format!("{stem}/pick-me"), kind: ArchiveKind::File },
        ];
        let (tools, exe, _data_home) = install_fixture(&dir, &release, false, entries);
        let bad_home = dir.join("blocker");
        std::fs::write(&bad_home, "not a directory").unwrap();
        let err = install_with(&release, &tools, &exe, &bad_home, &temp_root, &mut |_| {}).unwrap_err();
        assert!(err.contains("desktop entry"), "{err}");
        assert_eq!(std::fs::read(&exe).unwrap(), b"old-binary");
        let leftovers: Vec<_> = std::fs::read_dir(exe.parent().unwrap()).unwrap().collect();
        assert_eq!(leftovers.len(), 1, "staging is cleaned up when the desktop entry fails");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_read_only_install_directory_fails_before_touching_the_desktop_entry() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("read-only");
        let temp_root = dir.join("tmp");
        let release = Release { version: "0.4.0".into(), date: "Dec 17, 2026".into(), notes: String::new() };
        let stem = asset_stem("0.4.0", host_target().unwrap()).unwrap();
        let entries = vec![
            ArchiveEntry { name: format!("{stem}/"), kind: ArchiveKind::Directory },
            ArchiveEntry { name: format!("{stem}/pick-me"), kind: ArchiveKind::File },
        ];
        let (tools, exe, data_home) = install_fixture(&dir, &release, false, entries);
        let bin_dir = exe.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&bin_dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let err = install_with(&release, &tools, &exe, &data_home, &temp_root, &mut |_| {}).unwrap_err();
        std::fs::set_permissions(&bin_dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(err.contains("Could not write the new binary"), "{err}");
        assert_eq!(std::fs::read(&exe).unwrap(), b"old-binary");
        assert!(!crate::desktop::entry_path(&data_home).exists(), "the desktop entry is not touched on failure");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tool_arguments_pin_https_and_never_use_a_shell() {
        let args = curl_download_args("https://github.com/x/y", Path::new("/tmp/out"));
        assert!(args.windows(2).any(|w| w == ["--proto", "=https"]));
        assert!(args.windows(2).any(|w| w == ["--proto-redir", "=https"]));
        assert!(args.iter().any(|a| a == "-o"));
        assert!(!args.iter().any(|a| a == "sh" || a == "-c"));
        let text_args = curl_text_args("https://api.github.com/repos/x/y/releases/latest");
        assert!(text_args.windows(2).any(|w| w == ["--max-filesize", "2097152"]));
        let list = tar_list_args(Path::new("/tmp/a.tar.gz"));
        assert_eq!(list.first().map(String::as_str), Some("tar"));
        let extract = tar_extract_args(Path::new("/tmp/a.tar.gz"), Path::new("/tmp/dir"));
        assert!(extract.iter().any(|a| a == "--no-same-owner"));
        assert!(extract.iter().any(|a| a == "--no-same-permissions"));
    }

    #[test]
    fn system_tools_reads_real_tar_archives_and_flags_symlinks() {
        let dir = temp_dir("real-tar");
        let stem = "pick-me-0.4.0-x86_64-unknown-linux-gnu";
        let pkg = dir.join(stem);
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(pkg.join("pick-me"), b"real-binary").unwrap();
        std::fs::write(pkg.join("LICENSE"), b"MIT").unwrap();
        let archive = dir.join("release.tar.gz");
        let status = std::process::Command::new("tar")
            .args(["-czf", archive.to_str().unwrap(), "-C", dir.to_str().unwrap(), stem])
            .status()
            .unwrap();
        assert!(status.success());
        let tools = SystemTools::new();
        let entries = tools.archive_entries(&archive).unwrap();
        assert!(entries.iter().any(|e| e.name == format!("{stem}/pick-me") && e.kind == ArchiveKind::File));
        assert!(entries.iter().any(|e| e.name == format!("{stem}/") && e.kind == ArchiveKind::Directory));
        validate_archive_entries(&entries, stem).unwrap();
        let out = dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        tools.extract(&archive, &out).unwrap();
        assert_eq!(std::fs::read(out.join(stem).join("pick-me")).unwrap(), b"real-binary");

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let link_pkg = dir.join("with-link");
            std::fs::create_dir_all(&link_pkg).unwrap();
            symlink("LICENSE", link_pkg.join("pick-me")).unwrap();
            std::fs::write(link_pkg.join("LICENSE"), b"MIT").unwrap();
            let link_archive = dir.join("link.tar.gz");
            let status = std::process::Command::new("tar")
                .args(["-czf", link_archive.to_str().unwrap(), "-C", link_pkg.to_str().unwrap(), "."])
                .status()
                .unwrap();
            assert!(status.success());
            let entries = tools.archive_entries(&link_archive).unwrap();
            assert!(entries.iter().any(|e| e.name.contains("pick-me") && e.kind == ArchiveKind::Other));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn mock_system_tools_reads_and_downloads_from_a_local_feed() {
        let dir = temp_dir("mock-feed");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("latest.json"),
            "{\"tag_name\":\"v999.0.0\",\"published_at\":\"2026-12-17T10:00:00Z\",\"body\":\"## New\\n- Mock\"}",
        )
        .unwrap();
        let release = check_latest(&SystemTools::mock(dir.clone())).unwrap().expect("mock release");
        assert_eq!(release.version, "999.0.0");
        assert_eq!(release.notes, "## New\n- Mock");

        let tools = SystemTools::mock(dir.clone());
        let target = host_target().unwrap();
        let stem = asset_stem("999.0.0", target).unwrap();
        let archive_url = tarball_url("999.0.0", target, &stem).unwrap();
        std::fs::write(dir.join(format!("{stem}.tar.gz")), b"mock-tarball").unwrap();
        std::fs::write(dir.join("SHA256SUMS"), format!("{}  {stem}.tar.gz\n", hex(&sha256(b"mock-tarball")))).unwrap();
        let dest = dir.join("download.tar.gz");
        tools.download(&archive_url, &dest).unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(), b"mock-tarball");
        assert!(tools.fetch_text(&sums_url("999.0.0")).unwrap().contains(&stem));

        let err = tools.download("https://example.invalid/..", &dest).unwrap_err();
        assert!(err.contains("mock"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn restart_wait_returns_only_after_the_previous_process_is_gone() {
        let dir = temp_dir("wait-pid");
        let proc_root = dir.join("proc");
        std::fs::create_dir_all(proc_root.join("424242")).unwrap();
        let cleanup_root = proc_root.clone();
        let remover = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(40));
            std::fs::remove_dir_all(cleanup_root.join("424242")).unwrap();
        });
        let started = Instant::now();
        wait_for_process(&proc_root, 424242, Duration::from_secs(2));
        assert!(started.elapsed() >= Duration::from_millis(30), "it waited for the old process");
        remover.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn spawn_restart_runs_the_installed_path_with_the_old_pid_marker() {
        use std::os::unix::fs::PermissionsExt;
        let dir = temp_dir("spawn-restart");
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("fake-pick-me");
        std::fs::write(&exe, "#!/bin/sh\nprintf '%s' \"$PICK_ME_RESTART_AFTER\" > \"$0.out\"\n").unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        spawn_restart(&exe).unwrap();
        let out = dir.join("fake-pick-me.out");
        let deadline = Instant::now() + Duration::from_secs(2);
        while !out.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(std::fs::read_to_string(&out).unwrap(), std::process::id().to_string());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|b| format!("{b:02x}")).collect()
    }
}
