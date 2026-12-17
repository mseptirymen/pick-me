# In-App Update Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Let users check for and install the latest GitHub release from the settings window, review the version/date/changelog in a modal, and restart into the new version, with no terminal and no shell-based injection surface.

**Architecture:** A new `src/update.rs` owns release checking, download/checksum verification, archive validation, staging and binary replacement behind a small `Tools` trait so tests inject a fake runner. `Shell` holds `UpdateState` and a generation counter; background threads post results back through `AppHandle::update`. The settings window's sidebar/footer shows check/update controls and swaps its content for an update modal; Rune's built-in `Tx::relaunch` restarts after an install.

**Tech Stack:** Rust 2024, rune + rune-kit (pinned rev `239089f`), existing `image`/Wayland dependencies; external `curl` and `tar` binaries only at runtime; no new crates.

**Spec:** `docs/superpowers/specs/2026-12-17-in-app-update-design.md`

## Global Constraints

- No `unsafe` code (`#![forbid(unsafe_code)]`) and no shell execution (`sh -c`); spawn `curl`/`tar` via `std::process::Command` with fixed argv.
- Update install is always user-triggered: the footer check is read-only; only `Update now` in the modal downloads/replaces anything.
- All update checks and installs run off the UI thread; tests must never touch the network.
- The update must not require root; a read-only install directory fails with a message and leaves the old binary intact.
- Keep the existing settings window behavior and tests passing; narrow layout mirrors the footer controls.
- Stage only the files a task touches; commit at the end of each task.

## Review Focus

- A hostile `tag_name` or release field appears in a URL, filename or command line: must be rejected as plain `MAJOR.MINOR.PATCH` before any use, so `..`, `/`, leading `-`, whitespace or shell metacharacters cannot escape or become options. (Task 1, Task 2)
- A corrupted or tampered tarball/`SHA256SUMS`, missing asset, missing checksum line or duplicate checksum line: install must fail closed, leave the old binary untouched and remove temp/staging files. (Task 2)
- An archive containing `..`, absolute paths, links/devices, an unexpected member or a symlinked `pick-me`: must be rejected before/during extraction and never write outside the private temp directory. (Task 2)
- A read-only/system install directory or desktop-entry failure: no privilege escalation, clear error, and the old binary remains the running one. (Task 2)
- A stale check result arriving after a newer check/install, or closing/reopening settings while installing: must not overwrite busy state, duplicate workers, lose the modal, or let Escape/close cancel an in-progress install. (Task 3, Task 5)

---

### Task 1: Update parsing, versions, dates and SHA-256

**Files:**
- Create: `src/update.rs`
- Modify: `src/main.rs` (add `mod update;`)
- Test: `src/update.rs` (`#[cfg(test)] mod tests`)

**Interfaces:**
- Consumes: `desktop` module later; at this task only std.
- Produces:
  - `pub struct Release { pub version: String, pub date: String, pub notes: String }`
  - `pub fn release_version(tag: &str) -> Result<String, String>`
  - `pub fn is_newer(latest: &str, current: &str) -> bool`
  - `pub fn format_release_date(published_at: &str) -> String`
  - `pub fn sha256(data: &[u8]) -> [u8; 32]`
  - `pub fn parse_sha256sums(text: &str, filename: &str) -> Result<[u8; 32], String>`
  - `pub fn target_triple_for_arch(arch: &str) -> Result<&'static str, String>`
  - `pub fn asset_stem(version: &str, target: &str) -> Result<String, String>`

- [ ] **Step 1: Write the failing tests**

Create `src/update.rs` with the test module below (implementation empty/unimplemented first, or write tests then add stubs returning `todo!()` so the module compiles):

```rust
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
        let json = r#"{
            "url": "https://api.github.com/repos/mseptirymen/pick-me/releases/1",
            "assets": [{"name": "untrusted"}],
            "tag_name": "v0.4.0",
            "draft": false,
            "published_at": "2026-12-17T10:00:00Z",
            "body": "## New\n- Faster \"picks\" and \\ paths\n- \u0022quoted\u0022"
        }"#;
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
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test update::tests`
Expected: FAIL/compile error because the functions do not exist.

- [ ] **Step 3: Implement the module**

Add `mod update;` beside the other modules in `src/main.rs`. In `src/update.rs` implement:

```rust
//! Checking GitHub releases and installing them safely.
//!
//! Network access shells out to curl and tar with fixed argument vectors (never a shell), and
//! everything downloaded is validated before the installed binary is replaced.

use std::path::Path;

pub const REPO: &str = "mseptirymen/pick-me";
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
```

Implement `sha256` fully:

```rust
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
```

Implement the minimal JSON top-level string parser used by `parse_release_json`:

```rust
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
                    if key == "tag_name" { tag = Some(value); } else { published_at = Some(value); }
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
```

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test update::tests`
Expected: PASS for all Task 1 tests.

- [ ] **Step 5: Commit**

```bash
git add src/update.rs src/main.rs
git commit -m "feat: add update release parsing and checksum primitives"
```

---

### Task 2: Download, archive validation and safe binary replacement

**Files:**
- Modify: `src/update.rs`
- Test: `src/update.rs`

**Interfaces:**
- Consumes: Task 1 functions; `desktop::install`, `std::path`.
- Produces:
  - `pub enum ArchiveKind { File, Directory, Other }`
  - `pub struct ArchiveEntry { pub name: String, pub kind: ArchiveKind }`
  - `pub trait Tools { fn fetch_text(&self, url: &str) -> Result<String, String>; fn download(&self, url: &str, dest: &Path) -> Result<(), String>; fn archive_entries(&self, archive: &Path) -> Result<Vec<ArchiveEntry>, String>; fn extract(&self, archive: &Path, dest: &Path) -> Result<(), String>; }`
  - `pub struct SystemTools;` implementing `Tools`
  - `pub enum InstallPhase { Downloading, Installing }`
  - `pub fn check_latest(tools: &dyn Tools) -> Result<Option<Release>, String>`
  - `pub fn install(release: &Release, tools: &dyn Tools, exe: &Path, data_home: &Path) -> Result<(), String>`
  - `pub fn install_with(release: &Release, tools: &dyn Tools, exe: &Path, data_home: &Path, temp_root: &Path, on_phase: &mut dyn FnMut(InstallPhase)) -> Result<(), String>`

- [ ] **Step 1: Write the failing tests**

Add tests with a `FakeTools` that returns canned GitHub JSON, stores fixtures per URL, writes tarball bytes, and creates the expected extracted binary file:

```rust
use std::cell::RefCell;
use std::collections::HashMap;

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
    let json = r#"{"tag_name":"v999.0.0","published_at":"2026-12-17T10:00:00Z","body":"## New\n- Faster"}"#;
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

fn install_fixture(dir: &std::path::Path, release: &Release, wrong_sum: bool, entries: Vec<ArchiveEntry>) -> (FakeTools, std::path::PathBuf, std::path::PathBuf) {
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
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn tool_arguments_pin_https_and_never_use_a_shell() {
    let args = curl_download_args("https://github.com/x/y", Path::new("/tmp/out"));
    assert!(args.windows(2).any(|w| w == ["--proto", "=https"]));
    assert!(args.windows(2).any(|w| w == ["--proto-redir", "=https"]));
    assert!(args.iter().any(|a| a == "-o"));
    assert!(!args.iter().any(|a| a == "sh" || a == "-c"));
    let list = tar_list_args(Path::new("/tmp/a.tar.gz"));
    assert_eq!(list.first().map(String::as_str), Some("tar"));
    let extract = tar_extract_args(Path::new("/tmp/a.tar.gz"), Path::new("/tmp/dir"));
    assert!(extract.iter().any(|a| a == "--no-same-owner"));
    assert!(extract.iter().any(|a| a == "--no-same-permissions"));
}
```

`curl_download_args`, `tar_list_args` and `tar_extract_args` are private helpers in `src/update.rs` returning `Vec<String>`; `SystemTools` calls them so tests pin the exact argv.

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test update::tests`
Expected: FAIL because `Tools`/`check_latest`/`install_with` do not exist.

- [ ] **Step 3: Implement the engine**

In `src/update.rs` add:

```rust
pub enum ArchiveKind {
    File,
    Directory,
    Other,
}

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

pub struct SystemTools;

const CURL_ARGS: [&str; 8] = [
    "-fsSL", "--proto", "=https", "--proto-redir", "=https", "--connect-timeout", "10", "--max-time", "120",
];
```

`SystemTools::fetch_text` runs `curl` with `CURL_ARGS` + `url` (short 30s timeout variant or reuse 120s) capturing stdout; `download` appends `["--max-filesize", "104857600", "-o", dest_str, url]`; `archive_entries` runs `tar -tzf <archive>` and `tar -tvzf <archive>`, checks line counts, and maps `d`→Directory, `-`→File, anything else→Other (this is how symlinks/hardlinks/devices are rejected); `extract` runs `tar --no-same-owner --no-same-permissions -xzf <archive> -C <dest>`. Use a helper:

```rust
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
```

Build URLs only from validated values:

```rust
fn tarball_url(version: &str, target: &str, stem: &str) -> Result<String, String> {
    if !valid_version(version) { return Err("release version is not valid".into()); }
    let _ = asset_stem(version, target)?;
    Ok(format!("{BASE_URL}/releases/download/v{version}/{stem}.tar.gz"))
}

fn sums_url(version: &str) -> String {
    format!("{BASE_URL}/releases/download/v{version}/SHA256SUMS")
}

fn curl_download_args(url: &str, dest: &Path) -> Vec<String> {
    let mut args: Vec<String> = CURL_ARGS.iter().map(|s| (*s).to_owned()).collect();
    args.extend(["--max-filesize".into(), "104857600".into(), "-o".into(), dest.to_string_lossy().into_owned(), url.to_owned()]);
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
```

The helper test in Step 1 calls `tar_list_args`/`tar_extract_args` and asserts the first element is `"tar"`; `SystemTools` uses `&args[1..]` as the argv for `Command::new("tar")`, and `curl` similarly uses the `CURL_ARGS` directly. Make sure the helper-test `assert!(list.first()...)` matches this (`Some("tar")`).

`check_latest(tools)` fetches `API_LATEST`, parses via `parse_release_json`, validates `release_version(&payload.tag)`, compares with `env!("CARGO_PKG_VERSION")`, and returns `Ok(Some(Release{version, date: format_release_date(&payload.published_at), notes: payload.notes}))` only if newer. Wrap tool failures with `"Could not check for updates."` but log detail with `eprintln!`.

`install_with` follows the spec order:

1. Validate `release.version`, `host_target()`, `asset_stem`.
2. Create private temp dir `temp_root.join(format!("pick-me-update-{}-{}", pid, nanos))` with `DirBuilder::new().mode(0o700)` (cfg unix) and a `struct TempDir` guard whose `Drop` removes it.
3. Call `on_phase(InstallPhase::Downloading)`; `tools.download(..., &archive_path)` and `tools.download(&sums_url, &sums_path)`.
4. Read archive bytes and sums; `parse_sha256sums`; compare `sha256(&archive_bytes)` byte-for-byte with expected; on mismatch return `"The update download failed its checksum check."`.
5. `on_phase(InstallPhase::Installing)`; get `entries = tools.archive_entries(&archive_path)?`; validate:
   - every entry kind is `File` or `Directory`;
   - every name is exactly `{stem}/`, `{stem}/pick-me` or `{stem}/LICENSE`;
   - `{stem}/pick-me` is present as `File`;
   - no duplicates.
   Then `tools.extract(&archive_path, temp.path())?`, verify `temp.path().join(stem).join("pick-me")` with `symlink_metadata` is a regular file and its canonical path starts with canonical temp path.
6. Refresh desktop entry **before** replacing the binary: `crate::desktop::install(exe, data_home).map_err(|e| format!("Could not refresh the desktop entry: {e}"))?;`
7. Stage beside `exe`: `let staging = parent.join(format!(".pick-me.new.{}", std::process::id()));` open with `OpenOptions::new().write(true).create_new(true).mode(0o755)` (Unix), copy the extracted binary, then `std::fs::rename(&staging, exe)`. On any error remove `staging` and return `"Could not replace {exe}: ..."`. This is the only write to the install directory, so a read-only directory fails here with the old binary intact.

`install` calls `install_with(..., &std::env::temp_dir(), &mut |_| {})`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test update::tests`
Expected: all Task 1 and Task 2 tests PASS. Also run `cargo test desktop` to confirm desktop tests still pass.

- [ ] **Step 5: Commit**

```bash
git add src/update.rs
git commit -m "feat: download verify and install update releases safely"
```

---

### Task 3: Update state, worker threads and relaunch wiring

**Files:**
- Modify: `src/update.rs` (add `UpdateState` and `is_busy` helpers)
- Modify: `src/main.rs` (`Shell` fields, methods, attach handle in `run`, tests)
- Modify: `src/picker.rs` (`open_settings` triggers check)
- Test: `src/main.rs` tests

**Interfaces:**
- Consumes: Task 2 `check_latest`, `install_with`, `SystemTools`, `InstallPhase`, `Release`.
- Produces:
  - `pub enum UpdateState { Idle, Checking { manual: bool }, UpToDate, Available(Release), Downloading(Release), Installing(Release), Restarting(Release), Failed { message: String, manual: bool, release: Option<Release> } }`
  - `UpdateState::is_busy(&self) -> bool` (Checking/Downloading/Installing/Restarting) and `is_installing` (Downloading/Installing/Restarting).
  - `Shell.app_handle: Option<rune::AppHandle<Shell>>`, `Shell.update_state: UpdateState`, `Shell.update_modal: bool`, `Shell.update_generation: u64`
  - `Shell::start_update_check(&mut self, manual: bool)`
  - `Shell::on_update_check(&mut self, generation: u64, result: Result<Option<Release>, String>)`
  - `Shell::open_update_modal(&mut self)`
  - `Shell::cancel_update_modal(&mut self)`
  - `Shell::confirm_update(&mut self)`
  - `Shell::on_install_phase(&mut self, generation: u64, release: &Release, phase: InstallPhase)`
  - `Shell::on_install_done(&mut self, generation: u64, release: Release, tx: &mut Tx)`
  - `Shell::on_install_failed(&mut self, generation: u64, release: Release, message: String)`

- [ ] **Step 1: Write the failing tests**

Add to `src/main.rs` tests:

```rust
use crate::update::UpdateState;

fn release(version: &str) -> crate::update::Release {
    crate::update::Release { version: version.into(), date: "Dec 17, 2026".into(), notes: "## New\n- Faster".into() }
}

#[test]
fn a_newer_check_result_is_offered_and_stale_results_are_ignored() {
    let mut shell = Shell::default();
    shell.update_state = UpdateState::Checking { manual: true };
    shell.update_generation = 2;
    shell.on_update_check(1, Ok(Some(release("9.9.9"))));
    assert_eq!(shell.update_state, UpdateState::Checking { manual: true }, "stale generation is dropped");
    shell.on_update_check(2, Ok(Some(release("0.4.0"))));
    assert_eq!(shell.update_state, UpdateState::Available(release("0.4.0")));
}

#[test]
fn automatic_check_failures_are_quiet_but_manual_ones_are_shown() {
    let mut shell = Shell::default();
    shell.update_generation = 1;
    shell.update_state = UpdateState::Checking { manual: false };
    shell.on_update_check(1, Err("offline".into()));
    assert_eq!(shell.update_state, UpdateState::Idle);
    shell.update_generation = 2;
    shell.update_state = UpdateState::Checking { manual: true };
    shell.on_update_check(2, Err("offline".into()));
    assert!(matches!(shell.update_state, UpdateState::Failed { manual: true, release: None, .. }));
}

#[test]
fn the_modal_only_opens_for_an_available_update_and_cancel_returns_to_it() {
    let mut shell = Shell::default();
    shell.open_update_modal();
    assert!(!shell.update_modal, "nothing available, no modal");
    shell.update_state = UpdateState::Available(release("0.4.0"));
    shell.open_update_modal();
    assert!(shell.update_modal);
    shell.cancel_update_modal();
    assert!(!shell.update_modal);
    assert!(matches!(shell.update_state, UpdateState::Available(_)), "cancel keeps the offer");
}

#[test]
fn confirm_update_marks_downloading_and_a_failed_install_keeps_the_modal_open() {
    let mut shell = Shell::default();
    shell.update_state = UpdateState::Available(release("0.4.0"));
    shell.update_modal = true;
    shell.confirm_update();
    let generation = shell.update_generation;
    assert_eq!(shell.update_state, UpdateState::Downloading(release("0.4.0")));
    shell.on_install_failed(generation, release("0.4.0"), "checksum mismatch".into());
    assert!(matches!(&shell.update_state, UpdateState::Failed { message, release: Some(_), .. } if message == "checksum mismatch"));
    assert!(shell.update_modal);
    shell.cancel_update_modal();
    assert!(!shell.update_modal);
    assert_eq!(shell.update_state, UpdateState::Available(release("0.4.0")));
}

#[test]
fn an_installing_update_cannot_be_cancelled_by_closing_the_modal() {
    let mut shell = Shell::default();
    shell.update_state = UpdateState::Installing(release("0.4.0"));
    shell.update_modal = true;
    shell.cancel_update_modal();
    assert!(shell.update_modal, "install cannot be cancelled");
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test main::tests::a_newer_check_result`
Expected: FAIL because `UpdateState` and the methods do not exist.

- [ ] **Step 3: Implement `UpdateState` and Shell methods**

In `src/update.rs`:

```rust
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
}
```

In `src/main.rs`, import `crate::update::{self, UpdateState}` and add fields to `Shell`:

```rust
pub(crate) app_handle: Option<rune::AppHandle<Shell>>,
pub(crate) update_state: UpdateState,
pub(crate) update_modal: bool,
pub(crate) update_generation: u64,
```

Add methods on `Shell`:

```rust
fn next_update_generation(&mut self) -> u64 {
    self.update_generation = self.update_generation.wrapping_add(1);
    self.update_generation
}

pub(crate) fn start_update_check(&mut self, manual: bool) {
    if self.update_state.is_busy() {
        return;
    }
    let generation = self.next_update_generation();
    self.update_state = UpdateState::Checking { manual };
    let Some(handle) = self.app_handle.clone() else { return };
    std::thread::spawn(move || {
        let result = update::check_latest(&update::SystemTools);
        handle.update(move |shell, _| shell.on_update_check(generation, result));
    });
}

pub(crate) fn on_update_check(&mut self, generation: u64, result: Result<Option<update::Release>, String>) {
    if generation != self.update_generation {
        return;
    }
    self.update_state = match result {
        Ok(Some(release)) => UpdateState::Available(release),
        Ok(None) if matches!(self.update_state, UpdateState::Checking { manual: true }) => UpdateState::UpToDate,
        Ok(None) => UpdateState::Idle,
        Err(message) if matches!(self.update_state, UpdateState::Checking { manual: true }) => {
            UpdateState::Failed { message, manual: true, release: None }
        }
        Err(_) => UpdateState::Idle,
    };
}

pub(crate) fn open_update_modal(&mut self) {
    if matches!(self.update_state, UpdateState::Available(_)) {
        self.update_modal = true;
    }
}

pub(crate) fn cancel_update_modal(&mut self) {
    if self.update_state.is_installing() {
        return;
    }
    self.update_modal = false;
    if let UpdateState::Failed { release: Some(release), .. } = &self.update_state {
        self.update_state = UpdateState::Available(release.clone());
    }
}

pub(crate) fn confirm_update(&mut self) {
    if self.update_state.is_busy() {
        return;
    }
    let release = match &self.update_state {
        UpdateState::Available(release) | UpdateState::Failed { release: Some(release), .. } => release.clone(),
        _ => return,
    };
    let generation = self.next_update_generation();
    self.update_state = UpdateState::Downloading(release.clone());
    let Some(handle) = self.app_handle.clone() else { return };
    let Ok(exe) = std::env::current_exe() else {
        self.on_install_failed(generation, release, "Could not find the running executable.".into());
        return;
    };
    let data_home = desktop::data_home();
    std::thread::spawn(move || {
        let phase_handle = handle.clone();
        let phase_release = release.clone();
        let mut on_phase = move |phase: update::InstallPhase| {
            let handle = phase_handle.clone();
            let release = phase_release.clone();
            handle.update(move |shell, _| shell.on_install_phase(generation, &release, phase));
        };
        let result = update::install_with(
            &release,
            &update::SystemTools,
            &exe,
            &data_home,
            &std::env::temp_dir(),
            &mut on_phase,
        );
        match result {
            Ok(()) => handle.update(move |shell, tx| shell.on_install_done(generation, release, tx)),
            Err(message) => handle.update(move |shell, _| shell.on_install_failed(generation, release, message)),
        }
    });
}

pub(crate) fn on_install_phase(&mut self, generation: u64, release: &update::Release, phase: update::InstallPhase) {
    if generation != self.update_generation {
        return;
    }
    self.update_state = match phase {
        update::InstallPhase::Downloading => UpdateState::Downloading(release.clone()),
        update::InstallPhase::Installing => UpdateState::Installing(release.clone()),
    };
}

pub(crate) fn on_install_done(&mut self, generation: u64, release: update::Release, tx: &mut Tx) {
    if generation != self.update_generation {
        return;
    }
    self.update_state = UpdateState::Restarting(release);
    tx.relaunch();
}

pub(crate) fn on_install_failed(&mut self, generation: u64, release: update::Release, message: String) {
    if generation != self.update_generation {
        return;
    }
    self.update_state = UpdateState::Failed { message, manual: true, release: Some(release) };
    self.update_modal = true;
}
```

Attach the app handle in `run()` after the `App` is created, before `shortcut::start`:

```rust
let shell_handle = app.handle();
let for_shell = shell_handle.clone();
shell_handle.update(move |shell, _| shell.app_handle = Some(for_shell));
```

In `src/picker.rs` `Panel::open_settings`, trigger the automatic check in the same shell update before `shell.open()`:

```rust
shell.update(move |shell, tx| {
    shell.sync_settings(tx, settings, settings_error);
    shell.start_update_check(false);
});
shell.open();
```

- [ ] **Step 4: Run tests and build**

Run: `cargo test main::tests update::tests`
Expected: all new state-machine tests plus earlier update tests PASS.
Run: `cargo build`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add src/update.rs src/main.rs src/picker.rs
git commit -m "feat: add update state and background worker wiring"
```

---

### Task 4: Footer controls in the sidebar and narrow layout

**Files:**
- Modify: `src/settings_dialog.rs`
- Modify: `src/picker.rs` (preview host stubs and `UpdateView`)
- Test: `src/settings_dialog.rs`

**Interfaces:**
- Consumes: `crate::update::UpdateState`, `Shell.update_state`, `Shell.update_modal`, `Shell::start_update_check`, `Shell::open_update_modal`.
- Produces:
  - `pub(crate) struct UpdateView<'a> { pub(crate) state: &'a UpdateState, pub(crate) modal: bool }`
  - `Host<S>` gains `pub(crate) check_updates: fn(&mut S, &mut Tx)` and `pub(crate) open_update: fn(&mut S, &mut Tx)`
  - `root(...)` gains an `update: UpdateView<'_>` parameter after `open_menu`.

- [ ] **Step 1: Write the failing tests**

Add to `src/settings_dialog.rs` tests:

```rust
fn update_release() -> crate::update::Release {
    crate::update::Release { version: "0.4.0".into(), date: "Dec 17, 2026".into(), notes: "## New\n- Faster".into() }
}

#[test]
fn the_sidebar_footer_has_a_version_and_check_button_that_checks_manually() {
    let mut runtime = shell_runtime();
    runtime.frame(0.0);
    assert!(runtime.presented("version-label").is_some());
    click(&mut runtime, "update-check");
    runtime.frame(0.0);
    assert_eq!(runtime.state.update_state, crate::update::UpdateState::Checking { manual: true });
}

#[test]
fn an_available_update_shows_an_update_action_in_the_sidebar_footer() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| shell.update_state = crate::update::UpdateState::Available(update_release()));
    runtime.frame(0.0);
    let action = rect(&runtime, "update-available");
    let version = rect(&runtime, "version-label");
    assert!(action[1] >= version[1] + version[3], "the action sits under the version");
    click(&mut runtime, "update-available");
    runtime.frame(0.0);
    assert!(runtime.state.update_modal, "clicking Update opens the modal in the next task");
}

#[test]
fn the_sidebar_shows_manual_check_outcomes_and_errors() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| shell.update_state = crate::update::UpdateState::UpToDate);
    runtime.frame(0.0);
    assert!(runtime.presented("update-status").is_some(), "Up to date is shown");
    runtime.update(|shell, _| {
        shell.update_state = crate::update::UpdateState::Failed {
            message: "Could not check for updates.".into(),
            manual: true,
            release: None,
        }
    });
    runtime.frame(0.0);
    assert!(runtime.presented("update-status").is_some(), "manual failure is shown");
}

#[test]
fn the_narrow_footer_keeps_update_controls_inside_the_card() {
    let mut runtime = Runtime::new(Shell::default(), view, (500.0, 440.0), Env::new(true, 2.0));
    runtime.update(|shell, _| shell.update_state = crate::update::UpdateState::Available(update_release()));
    runtime.frame(0.0);
    let [_, card_y, _, card_h] = rect(&runtime, "settings-dialog");
    let [_, action_y, _, action_h] = rect(&runtime, "update-available");
    assert!(action_y + action_h <= card_y + card_h, "the action stays inside the card");
    click(&mut runtime, "update-available");
    runtime.frame(0.0);
    assert!(runtime.state.update_modal);
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test settings_dialog::tests::the_sidebar_footer`
Expected: FAIL because the keys/view do not exist.

- [ ] **Step 3: Implement footer controls**

In `src/settings_dialog.rs`:

1. Imports: `use rune::tok::{self, type_};` (already) and `use crate::update::{Release, UpdateState};`.
2. Add static refresh icon `REFRESH_ICON` (a circular arrow SVG, `name: "settings-refresh"`, `view: 24.0`).
3. Add `UpdateView`:

```rust
#[derive(Clone, Copy)]
pub(crate) struct UpdateView<'a> {
    pub(crate) state: &'a UpdateState,
    pub(crate) modal: bool,
}
```

4. Add to `Host<S>`:
```rust
pub(crate) check_updates: fn(&mut S, &mut Tx),
pub(crate) open_update: fn(&mut S, &mut Tx),
```
Add shell callbacks:
```rust
fn shell_check_updates(shell: &mut Shell, _tx: &mut Tx) { shell.start_update_check(true); }
fn shell_open_update(shell: &mut Shell, _tx: &mut Tx) { shell.open_update_modal(); }
```
In `Shell::view`, populate `host` fields and build:
```rust
let update = UpdateView {
    state: &shell.update_state,
    modal: shell.update_modal,
};
root(cx, tok::theme(dark), dark, shell.settings.clone(), &shell.settings_error, shell.open_menu, update, shortcut, host)
```
In `src/picker.rs` preview: add no-op callbacks `panel_check_updates`, `panel_open_update`, then build `UpdateView { state: &crate::update::UpdateState::Idle, modal: false }` — store `let idle = crate::update::UpdateState::Idle;` on the stack and pass `UpdateView { state: &idle, modal: false }` to `root`, plus the new host fields. (No new Panel fields needed.)

5. Add a small icon button helper and footer helpers:

```rust
fn update_check_button<S: 'static>(theme: tok::Theme, busy: bool, host: Host<S>) -> El {
    row()
        .key("update-check")
        .role("button")
        .label("Check for updates")
        .focusable(true)
        .disabled(busy)
        .size(20.0, 20.0)
        .center()
        .radius(5.0)
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx: &mut Tx| (host.check_updates)(state, tx))
        .child(icon(&REFRESH_ICON, 13.0).color(theme.text_secondary))
}

fn update_action_button<S: 'static>(key: &'static str, label: String, theme: tok::Theme, on_press: fn(&mut S, &mut Tx)) -> El {
    row()
        .key(key)
        .role("button")
        .label(label.clone())
        .focusable(true)
        .h(24.0)
        .px(9.0)
        .center()
        .radius(6.0)
        .fill(theme.control_track)
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx: &mut Tx| on_press(state, tx))
        .child(text(label).font(type_::LABEL).color(theme.text))
}

fn update_progress_text(state: &UpdateState) -> String {
    match state {
        UpdateState::Downloading(release) => format!("Downloading {}…", release.version),
        UpdateState::Installing(_) => "Installing…".to_owned(),
        UpdateState::Restarting(_) => "Restarting…".to_owned(),
        _ => String::new(),
    }
}

fn update_footer_lines<S: 'static>(theme: tok::Theme, update: &UpdateView<'_>, host: Host<S>) -> Vec<El> {
    let mut lines = Vec::new();
    match update.state {
        UpdateState::Checking { .. } => lines.push(text("Checking…".to_owned()).key("update-status").font(type_::LABEL).color(theme.text_secondary)),
        UpdateState::UpToDate => lines.push(text("Up to date".to_owned()).key("update-status").font(type_::LABEL).color(theme.text_secondary)),
        UpdateState::Available(release) => lines.push(update_action_button(
            "update-available",
            format!("Update to {}", release.version),
            theme,
            host.open_update,
        )),
        UpdateState::Failed { message, manual: true, release: None } => lines.push(
            text(message.clone()).key("update-status").font(type_::LABEL).color(rune::oklch(0.68, 0.2, 25.0)).wrap(),
        ),
        UpdateState::Downloading(_) | UpdateState::Installing(_) | UpdateState::Restarting(_) => {
            lines.push(text(update_progress_text(update.state)).key("update-status").font(type_::LABEL).color(theme.text_secondary));
        }
        _ => {}
    }
    lines
}
```

Implement `update_progress_label(state) -> &'static str`: Downloading → “Downloading…”, Installing → “Installing…”, Restarting → “Restarting…”, else “”. In footer, show `"Downloading 0.4.0…"` style if release in state; match arm can format with release.version.

6. Replace `sidebar(...)` footer block with:
```rust
.child(
    col()
        .gap(4.0)
        .child(
            col()
                .gap(2.0)
                .child(text("Pick Me").key("app-name").font(type_::BODY).color(theme.text))
                .child(
                    row()
                        .gap(4.0)
                        .center_y()
                        .child(
                            text(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .key("version-label")
                                .font(type_::LABEL)
                                .color(theme.text_secondary.alpha(0.8)),
                        )
                        .child(update_check_button(theme, update.state.is_busy(), host)),
                ),
        )
        .children(update_footer_lines(theme, update, host)),
)
```

Thread `UpdateView<'_>` through `sidebar`, `two_pane`, `centered`, `root`. For the narrow `centered` card, change `dialog_footer` to take `update: Option<&UpdateView<'_>>` (or a separate `narrow_footer`) and render version + check button + update lines in a row/column that stays inside the card. Keep the existing `"settings-footer"` key on the version text so existing tests still find it. Wide footer can keep showing only `settings_error`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test settings_dialog` and `cargo build`.
Expected: all settings tests pass, including the new footer tests and existing `the_narrow_shortcuts_page_keeps_its_content_inside_the_card`.

- [ ] **Step 5: Commit**

```bash
git add src/settings_dialog.rs src/picker.rs
git commit -m "feat: show update controls in the settings footer"
```

---

### Task 5: The update modal

**Files:**
- Modify: `src/settings_dialog.rs`
- Modify: `src/picker.rs` (preview callbacks)
- Test: `src/settings_dialog.rs`

**Interfaces:**
- Consumes: Task 3 `Shell::cancel_update_modal`, `Shell::confirm_update`, `Shell::on_key`; Task 4 `UpdateView`, `Host`, `root`.
- Produces:
  - `Host<S>` gains `pub(crate) cancel_update: fn(&mut S, &mut Tx)` and `pub(crate) install_update: fn(&mut S, &mut Tx)`.
  - Update modal rendered by `root` when `update.modal` and state has a release.

- [ ] **Step 1: Write the failing tests**

Add to `src/settings_dialog.rs` tests:

```rust
#[test]
fn clicking_update_opens_the_modal_with_version_date_changelog_and_actions() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| shell.update_state = crate::update::UpdateState::Available(update_release()));
    runtime.frame(0.0);
    click(&mut runtime, "update-available");
    runtime.frame(0.0);
    assert!(runtime.state.update_modal);
    assert!(runtime.presented("update-modal").is_some());
    assert!(runtime.presented("update-version").is_some());
    assert!(runtime.presented("update-date").is_some());
    assert!(runtime.presented("update-notes-card").is_some());
    assert!(runtime.presented("update-install").is_some());
    assert!(runtime.presented("update-cancel").is_some());
    assert!(runtime.presented("settings-window").is_none(), "the settings pane is swapped out");
}

#[test]
fn cancelling_the_modal_returns_to_the_settings_panel() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| {
        shell.update_state = crate::update::UpdateState::Available(update_release());
        shell.update_modal = true;
    });
    runtime.frame(0.0);
    click(&mut runtime, "update-cancel");
    runtime.frame(0.0);
    assert!(!runtime.state.update_modal);
    assert!(runtime.presented("settings-window").is_some());
    assert!(runtime.presented("update-modal").is_none());
}

#[test]
fn update_now_starts_installing_and_shows_progress_instead_of_actions() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| {
        shell.update_state = crate::update::UpdateState::Available(update_release());
        shell.update_modal = true;
    });
    runtime.frame(0.0);
    click(&mut runtime, "update-install");
    runtime.frame(0.0);
    assert_eq!(runtime.state.update_state, crate::update::UpdateState::Downloading(update_release()));
    assert!(runtime.presented("update-progress").is_some());
    assert!(runtime.presented("update-install").is_none());
    assert!(runtime.presented("update-cancel").is_none());
}

#[test]
fn a_failed_install_shows_the_error_and_retry_actions_in_the_modal() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| {
        shell.update_state = crate::update::UpdateState::Failed {
            message: "The update download failed its checksum check.".into(),
            manual: true,
            release: Some(update_release()),
        };
        shell.update_modal = true;
    });
    runtime.frame(0.0);
    assert!(runtime.presented("update-error").is_some());
    assert!(runtime.presented("update-install").is_some());
    assert!(runtime.presented("update-cancel").is_some());
}

#[test]
fn escape_cancels_the_modal_to_settings_and_never_cancels_an_install() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| {
        shell.update_state = crate::update::UpdateState::Available(update_release());
        shell.update_modal = true;
    });
    runtime.frame(0.0);
    runtime.key(escape_event());
    runtime.frame(0.0);
    assert!(!runtime.state.update_modal, "Escape returns to the settings panel");
    assert!(!runtime.state.done, "the window stays open");

    runtime.update(|shell, _| {
        shell.update_state = crate::update::UpdateState::Installing(update_release());
        shell.update_modal = true;
    });
    runtime.frame(0.0);
    runtime.key(escape_event());
    runtime.frame(0.0);
    assert!(runtime.state.update_modal, "install cannot be cancelled by Escape");
    assert!(!runtime.state.done);
}

#[test]
fn closing_the_settings_window_while_idle_clears_the_modal_but_keeps_a_busy_install() {
    let mut runtime = shell_runtime();
    runtime.update(|shell, _| {
        shell.update_state = crate::update::UpdateState::Available(update_release());
        shell.update_modal = true;
    });
    runtime.update(|shell, tx| on_close(shell, tx));
    assert!(!runtime.state.update_modal);
    assert!(runtime.state.done);

    let mut runtime = shell_runtime();
    runtime.update(|shell, _| {
        shell.update_state = crate::update::UpdateState::Installing(update_release());
        shell.update_modal = true;
        shell.done = false;
    });
    runtime.update(|shell, tx| on_close(shell, tx));
    assert!(runtime.state.update_modal, "a running install stays in progress");
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test settings_dialog::tests::clicking_update_opens_the_modal`
Expected: FAIL — no modal renderer yet.

- [ ] **Step 3: Implement the modal**

In `src/settings_dialog.rs`:

1. Add callbacks to `Host<S>`:
```rust
pub(crate) cancel_update: fn(&mut S, &mut Tx),
pub(crate) install_update: fn(&mut S, &mut Tx),
```
with shell functions:
```rust
fn shell_cancel_update(shell: &mut Shell, _tx: &mut Tx) { shell.cancel_update_modal(); }
fn shell_install_update(shell: &mut Shell, _tx: &mut Tx) { shell.confirm_update(); }
```
and no-op `panel_cancel_update`/`panel_install_update` in `src/picker.rs` preview.

2. Add a primary/secondary dialog button helper:
```rust
fn dialog_button<S: 'static>(key: &'static str, label: &'static str, primary: bool, theme: tok::Theme, on_press: fn(&mut S, &mut Tx)) -> El {
    let fill = if primary { theme.text } else { theme.control_track };
    let color = if primary { theme.card } else { theme.text };
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .h(28.0)
        .px(12.0)
        .center()
        .radius(7.0)
        .fill(fill)
        .hover(theme.hover)
        .on_press_tx(move |state: &mut S, tx: &mut Tx| on_press(state, tx))
        .child(text(label.to_owned()).font(type_::LABEL).color(color))
}
```

3. Add `update_modal<S: 'static>(kit: &Kit, theme: tok::Theme, update: &UpdateView<'_>, host: Host<S>) -> El`:
- Extract release: `let release = release_of(update.state).expect("modal requires a release");` where `release_of` matches `Available`/`Downloading`/`Installing`/`Restarting`/`Failed{release:Some(_)}` returning `&Release`.
- Return a full-size card:
```rust
col()
    .key("update-modal")
    .w_full()
    .h_full()
    .fill(theme.card)
    .padding(20.0)
    .gap(16.0)
    .child(
        row()
            .h(26.0)
            .center_y()
            .child(text("Update Pick Me".to_owned()).font(type_::TITLE).color(theme.text))
            .child(spacer())
            .child(close_button(theme, host.cancel_update)),
    )
    .child(el().h(1.0).w_full().fill(theme.separator))
    .child(
        col()
            .gap(2.0)
            .child(text(format!("Pick Me {}", release.version)).key("update-version").font(type_::BODY).color(theme.text))
            .child(text(format!("Released {}", release.date)).key("update-date").font(type_::LABEL).color(theme.text_secondary)),
    )
    .child(
        col()
            .key("update-notes-card")
            .grow(1.0)
            .min_h(0.0)
            .fill(theme.bg)
            .border(1.0, theme.separator)
            .radius(10.0)
            .padding(12.0)
            .child(
                col()
                    .grow(1.0)
                    .min_h(0.0)
                    .scroll(rune::ScrollSpec::default())
                    .child(Markdown::new(release.notes.clone()).build(kit)),
            ),
    )
    .child(update_modal_footer(theme, update.state, host))
```

`update_modal_footer` renders:
- If `state.is_installing()`: a row with text progress (`"Downloading 0.4.0…"` / `"Installing…"` / `"Restarting…"`) key `"update-progress"` in `type_::LABEL` muted.
- Else (Available or Failed with release): if `Failed { message, .. }` add `text(message.clone()).key("update-error").font(type_::LABEL).color(rune::oklch(0.68, 0.2, 25.0)).wrap()` above/beside; controls row with spacer, Cancel (`dialog_button("update-cancel", "Cancel", false, theme, host.cancel_update)`), and Update now (`dialog_button("update-install", "Update now", true, theme, host.install_update)`).

4. In `root`, when `update.modal` and `release_of(update.state).is_some()`, use `update_modal(&kit, theme, &update, host)` as the base instead of two-pane/centered; keep layer overlay mounting.

5. Update `on_key`:
```rust
Key::Escape => {
    if shell.update_modal {
        shell.cancel_update_modal();
    } else {
        shell_close(shell, tx);
    }
    true
}
```
`cancel_update_modal` ignores busy installs, so Escape never cancels/restarts an install.

6. Update `on_close`: before returning to the picker, if `shell.update_modal && !shell.update_state.is_installing()` call `shell.cancel_update_modal()` (so closing the window hides the modal but a running install keeps progress state). Keep existing shortcut cancel/panel show logic.

- [ ] **Step 4: Run tests to verify they pass**

Run: `cargo test settings_dialog` and `cargo test`.
Expected: all tests PASS (including new modal tests and existing test suite).

- [ ] **Step 5: Commit**

```bash
git add src/settings_dialog.rs src/picker.rs
git commit -m "feat: add the update modal with release details and actions"
```

---

### Task 6: Documentation and final verification

**Files:**
- Modify: `README.md`
- Modify: `AGENTS.md`
- Modify: `docs/RELEASING.md` (if update path mention needed)
- Test: commands below

- [ ] **Step 1: Update README**

Replace the “To update” paragraph with a description of opening Settings, the footer update check/icon, and the Update → Update now flow; note the installer command remains for fresh installs and that updating never runs without confirmation.

- [ ] **Step 2: Update AGENTS.md**

Add a concise “Updates” section: `src/update.rs` owns release checks/downloads/checksum/archive validation/staging; no shell execution; `tag_name` must be plain semver; `SHA256SUMS` verified in Rust; archive member allowlist; desktop entry refreshed before rename; no root; restart uses `Tx::relaunch`; settings footer/modal behavior and that install is always user-triggered.

- [ ] **Step 3: Run full verification**

```sh
cargo test
cargo build
cargo run -- --snap target/settings.png --scene settings
timeout 10 ./target/debug/pick-me --open
```

Expected: tests pass, build succeeds, preview renders, live run opens the panel briefly and is killed by timeout.

- [ ] **Step 4: Commit**

```bash
git add README.md AGENTS.md docs/RELEASING.md
git commit -m "docs: describe in-app updates and updater safety rules"
```
