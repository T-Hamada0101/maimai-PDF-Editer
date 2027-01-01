//! Local-only checks. Never resolve a name or dereference a URL while inspecting it.
use anyhow::{Result, bail};
use serde_json::{Value, json};
use std::{collections::BTreeSet, path::Path};
use unicode_normalization::UnicodeNormalization;
use unicode_script::{Script, UnicodeScript};
use url::Url;

#[derive(Debug)]
pub struct InputWarning;
impl std::fmt::Display for InputWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("簡易検査で注意点があります。GUI で詳細検査を行ってください。")
    }
}
impl std::error::Error for InputWarning {}

fn hidden(c: char) -> bool {
    c.is_control()
        || matches!(c,'\u{ad}'|'\u{61c}'|'\u{180e}'|'\u{200b}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2060}'..='\u{206f}'|'\u{feff}'|'\u{e0000}'..='\u{e007f}')
}
const WINDOW: usize = 65536;
pub fn pdf_name(token: &[u8]) -> &[u8] {
    let part = &token[..token.len().min(24)];
    let len = part
        .iter()
        .position(|b| b.is_ascii_whitespace() || *b == 0 || b"()<>[]{}/%".contains(b))
        .unwrap_or(part.len());
    &part[..len]
}
pub fn quick(path: &Path, data: &[u8]) -> Result<Vec<&'static str>> {
    let mut notes = Vec::new();
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    if name.contains(hidden) {
        notes.push("ファイル名に不可視文字または文字方向の制御があります。")
    }
    let lead = &data[..data.len().min(1024)];
    if lead.starts_with(b"MZ")
        && lead.get(60..64).is_some_and(|v| {
            let at = u32::from_le_bytes(v.try_into().unwrap()) as usize;
            data.get(at..at + 4) == Some(b"PE\0\0")
        })
    {
        bail!("Windows実行ファイルのヘッダーを検出したため開けません。")
    }
    let pos = lead
        .windows(5)
        .position(|w| w == b"%PDF-")
        .ok_or_else(|| anyhow::anyhow!("有効なPDFではありません。PDF識別子がありません。"))?;
    if pos != 0 {
        notes.push("PDF識別子の前に別のデータがあります。")
    }
    if !matches!(
        lead.get(pos + 5..pos + 8),
        Some([b'1', b'.', b'0'..=b'7'] | [b'2', b'.', b'0'])
    ) {
        notes.push("PDFの版表記を確認できません。")
    }
    let tail = &data[data.len().saturating_sub(WINDOW)..];
    match tail.windows(5).rposition(|w| w == b"%%EOF") {
        None => notes.push("末尾付近にPDF終了記号がありません。"),
        Some(i) if tail[i + 5..].iter().any(|c| !c.is_ascii_whitespace()) => {
            notes.push("PDF終了記号の後にデータがあります。")
        }
        _ => {}
    }
    // Hints only. Limit work even on huge or malformed inputs.
    let parts = if data.len() <= WINDOW * 2 {
        [data, &[][..]]
    } else {
        [&data[..WINDOW], tail]
    };
    for slice in parts {
        if slice.split(|c| *c == b'/').skip(1).any(|v| {
            matches!(
                pdf_name(v),
                b"JS"
                    | b"JavaScript"
                    | b"Launch"
                    | b"SubmitForm"
                    | b"EmbeddedFile"
                    | b"RichMedia"
                    | b"XFA"
            )
        }) {
            notes.push("スクリプト・外部動作・添付などを示す記述があります。");
            break;
        }
    }
    Ok(notes)
}

#[derive(Default)]
struct Check {
    notes: BTreeSet<&'static str>,
    danger: bool,
    blocked: bool,
}
impl Check {
    fn note(&mut self, msg: &'static str) {
        self.notes.insert(msg);
    }
    fn high(&mut self, msg: &'static str) {
        self.danger = true;
        self.note(msg)
    }
    fn block(&mut self, msg: &'static str) {
        self.blocked = true;
        self.note(msg)
    }
    fn domain(&mut self, host: &str) -> String {
        if host.starts_with('[') || host.parse::<std::net::IpAddr>().is_ok() {
            self.note("IPアドレスの直接指定");
            return host.to_owned();
        }
        let (unicode, status) = idna::domain_to_unicode(host);
        if status.is_err() {
            self.block("ドメインを復号できません");
            return host.to_owned();
        }
        for label in unicode.split('.') {
            if label.chars().any(|c| {
                !c.is_ascii_alphanumeric()
                    && c != '-'
                    && c != 'ー'
                    && !matches!(
                        c.script(),
                        Script::Han | Script::Katakana | Script::Hiragana
                    )
            }) {
                self.note("日本語・英数字以外の文字を含むドメイン");
            }
            if label.chars().any(|c| c.is_ascii_alphabetic())
                && label.chars().any(|c| {
                    matches!(
                        c.script(),
                        Script::Cyrillic | Script::Greek | Script::Cherokee
                    )
                })
            {
                self.high(
                    "同じドメインラベルに英字とキリル・ギリシャ・チェロキー文字のいずれかが混在",
                );
            }
        }
        unicode
    }
    fn compare(&mut self, label: &str, url: &Url) {
        if label.contains(hidden) {
            self.high("表示文字に不可視文字があります")
        }
        let normalized: String = label.nfkc().filter(|&c| !hidden(c)).collect();
        let text = normalized
            .trim()
            .trim_matches(['「', '」', '(', ')', '<', '>', '。']);
        let full = matches!(text.split_once("://"),Some((s,_)) if s.eq_ignore_ascii_case("http")||s.eq_ignore_ascii_case("https"));
        let visible = if full {
            Url::parse(text).ok()
        } else {
            bare(text)
        };
        let Some(shown) = visible else {
            self.note("表示URLを照合できません");
            return;
        };
        self.domain(shown.host_str().unwrap_or(""));
        if hostname(&shown) != hostname(url) {
            self.high("表示と実際のホストが異なります")
        }
        if (full && shown.scheme() != url.scheme())
            || ((full || shown.port().is_some()) && shown.port() != url.port())
        {
            self.high("表示と実際の通信方式またはポートが異なります")
        }
        if full
            && (shown.path() != url.path()
                || shown.query() != url.query()
                || shown.fragment() != url.fragment())
        {
            self.note("表示と実際のパス・パラメーター等に相違");
        }
    }
    fn nested(&mut self, outer: &Url) -> BTreeSet<String> {
        let mut hosts = BTreeSet::new();
        let mut stack = vec![(outer.clone(), 0)];
        let mut seen = BTreeSet::new();
        let mut budget = 256;
        while let Some((url, depth)) = stack.pop() {
            if !seen.insert(url.as_str().to_owned()) {
                continue;
            }
            let mut vals = url
                .query_pairs()
                .map(|(_, v)| v.into_owned())
                .chain(url.fragment().map(str::to_string));
            let host = hostname(&url);
            let proof = under(host, "urldefense.com") || under(host, "urldefense.proofpoint.com");
            let wrapped = proof
                || [
                    "safelinks.protection.outlook.com",
                    "protect.mimecast.com",
                    "protect-us.mimecast.com",
                    "clicktime.symantec.com",
                    "secure-web.cisco.com",
                ]
                .iter()
                .any(|s| under(host, s));
            if wrapped {
                self.note("メール保護サービスの経由リンク")
            }
            let mut extra = Vec::new();
            if proof {
                if let Some((v, _)) = url
                    .path()
                    .strip_prefix("/v3/__")
                    .and_then(|p| p.split_once("__;"))
                {
                    extra.push(v.to_owned())
                }
                if url.path() == "/v2/url"
                    && let Some((_, v)) = url.query_pairs().find(|(k, _)| k == "u")
                {
                    extra.push(v.replace('_', "/").replace('-', "%"))
                }
            }
            for mut v in extra.into_iter().chain(&mut vals) {
                if budget == 0 {
                    self.block("転送候補の検査上限");
                    return hosts;
                }
                budget -= 1;
                for pass in 0..=2 {
                    let input = if v.starts_with("//") {
                        format!("https:{v}")
                    } else {
                        v.clone()
                    };
                    if let Ok(inner) = Url::parse(&input)
                        && matches!(inner.scheme(), "https" | "http")
                    {
                        if depth >= 4
                            || seen.len() + stack.len() >= 32
                            || inner.as_str().len() > 8192
                        {
                            self.block("転送先の深さ・件数・長さの上限");
                            return hosts;
                        }
                        let dest = hostname(&inner);
                        self.domain(dest);
                        if !inner.username().is_empty() || inner.password().is_some() {
                            self.block("転送候補に認証情報があります")
                        }
                        if dest != host {
                            hosts.insert(dest.to_owned());
                            if registered(dest) != registered(host) {
                                self.note("異なる登録ドメインへの転送候補")
                            }
                            if pass > 0 || inner.scheme() == "http" {
                                self.high("多重符号化またはHTTPの転送候補")
                            }
                        }
                        stack.push((inner, depth + 1));
                        break;
                    }
                    if pass == 2 || !v.contains('%') {
                        break;
                    }
                    // Percent-decode one value without treating it as a query string.
                    let Some(decoded) = decode(&v) else {
                        self.note("転送候補の符号化が不明");
                        break;
                    };
                    if decoded == v {
                        break;
                    }
                    v = decoded;
                }
            }
        }
        hosts
    }
}
fn under(h: &str, d: &str) -> bool {
    h == d || h.strip_suffix(d).is_some_and(|p| p.ends_with('.'))
}
fn hostname(url: &Url) -> &str {
    url.host_str()
        .unwrap_or("")
        .strip_suffix('.')
        .unwrap_or(url.host_str().unwrap_or(""))
}
fn registered(h: &str) -> &str {
    psl::domain_str(h).unwrap_or(h)
}
fn decode(s: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = s.bytes();
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let a = (bytes.next()? as char).to_digit(16)?;
            let b = (bytes.next()? as char).to_digit(16)?;
            (16 * a + b) as u8
        } else {
            b
        })
    }
    String::from_utf8(out).ok()
}
fn bare(text: &str) -> Option<Url> {
    let name = text.trim_start_matches("URL:").trim_start();
    if !name.contains('.') || name.contains(['@', '\\']) {
        return None;
    }
    let u = Url::parse(&format!("https://{name}")).ok()?;
    hostname(&u).contains('.').then_some(u)
}
fn parse_target(raw: &str) -> Option<Url> {
    if raw.len() > 8192
        || raw.contains(|c: char| {
            hidden(c) || c.is_whitespace() || matches!(c, '\\' | '"' | '<' | '>')
        })
    {
        return None;
    }
    let (scheme, rest) = raw.split_once("://")?;
    if !scheme.eq_ignore_ascii_case("https") && !scheme.eq_ignore_ascii_case("http") {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains(['@', '%']) || decode(raw)?.contains(hidden) {
        return None;
    }
    let u = Url::parse(raw).ok()?;
    if !u.username().is_empty() || u.password().is_some() || u.as_str().len() > 8192 {
        return None;
    }
    if let Some(url::Host::Domain(host)) = u.host() {
        let h = host.strip_suffix('.').unwrap_or(host);
        if h.len() > 253
            || h.split('.').any(|l| {
                l.is_empty()
                    || l.len() > 63
                    || l.starts_with('-')
                    || l.ends_with('-')
                    || !l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        {
            return None;
        }
    }
    Some(u)
}
pub fn assess(label: &str, raw: &str) -> Value {
    let mut c = Check::default();
    let mut out = json!({});
    if let Some(url) = parse_target(raw) {
        let h = hostname(&url);
        let unicode = c.domain(h);
        c.compare(label, &url);
        if url.scheme() == "http" {
            c.note("暗号化されていないHTTP")
        }
        if url.port().is_some() {
            c.note("標準以外のポート")
        }
        if ["bit.ly", "tinyurl.com", "t.co", "goo.gl", "is.gd"]
            .iter()
            .any(|s| under(h, s))
        {
            c.note("短縮URLの可能性")
        }
        let nested = c.nested(&url);
        out = json!({"host":h,"unicode":unicode,"domain":registered(h),"nested":nested,
            "preview":url[..url::Position::AfterPath].to_string(),"url":url.as_str()});
    } else if raw
        .get(..7)
        .is_some_and(|s| s.eq_ignore_ascii_case("mailto:"))
    {
        let mail = raw[7..].split(['?', '#']).next().unwrap_or("");
        if mail.len() <= 254
            && mail.matches('@').count() == 1
            && mail
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
        {
            out["mail"] = json!(mail)
        }
        c.block("メールアプリは起動しません");
    } else {
        c.block("未対応の動作・不正なURL・認証情報などのため開けません");
    }
    out["level"] = json!(if c.blocked {
        3
    } else if c.danger {
        2
    } else if c.notes.is_empty() {
        0
    } else {
        1
    });
    if c.notes.len() == 1 && c.notes.contains("表示URLを照合できません") {
        out["unmatched"] = json!(true);
    }
    out["notes"] = json!(c.notes);
    out
}

pub fn inspect_text(text: &str) -> Vec<&'static str> {
    let mut seen = BTreeSet::new();
    let mut c = Check::default();
    let normalized: String = text.nfkc().collect();
    let text = normalized.as_str();
    for word in text.split(|ch: char| {
        ch.is_whitespace() || "「」『』【】、。・,;!|*:/?#\\()[]{}<>\"'".contains(ch)
    }) {
        if !word.contains('.')
            || !(word.to_ascii_lowercase().contains("xn--")
                || word.chars().any(|ch| {
                    matches!(
                        ch.script(),
                        Script::Cyrillic | Script::Greek | Script::Cherokee
                    )
                }))
        {
            continue;
        }
        if word.len() > 1024 || seen.len() >= 128 {
            c.note("本文のドメイン検査上限");
            break;
        }
        if seen.insert(word) {
            if let Some(u) = bare(word) {
                c.domain(hostname(&u));
            } else {
                c.note("本文のドメインの文字種を確認できません")
            }
        }
    }
    c.notes.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bounded_pdf_preflight() {
        let path = Path::new("release.1.pdf");
        let data = b"%PDF-1.7\n%%EOF\n";
        assert!(quick(path, data).unwrap().is_empty());
        assert!(
            quick(path, b"%PDF-1.7\n%%EOF\nstartxref\n0\n%%EOF\n")
                .unwrap()
                .is_empty()
        );
        assert!(quick(path, b"%PDF-1.7\n/JSWord\n%%EOF").unwrap().is_empty());
        assert!(quick(path, b"%PDF-1.7\n/JS2\n%%EOF").unwrap().is_empty());
        assert!(
            quick(path, b"%PDF-1.3\n/JS$nqqT/$.\n%%EOF")
                .unwrap()
                .is_empty()
        );
        let mut split = data.to_vec();
        split.resize(WINDOW - 3, b' ');
        split.extend_from_slice(b"/JavaScript\n%%EOF");
        assert!(!quick(path, &split).unwrap().is_empty());
        for raw in [
            b"junk%PDF-1.7\n%%EOF".as_slice(),
            b"%PDF-1.7\n%%EOF\nextra",
            b"%PDF-2.0\n/JS 7 0 R\n%%EOF",
            b"%PDF-1.7\n",
        ] {
            assert!(!quick(path, raw).unwrap().is_empty())
        }
        assert!(
            !quick(Path::new("bill\u{202e}.pdf"), data)
                .unwrap()
                .is_empty()
        );
        assert!(quick(path, b"not pdf").is_err());
        let mut false_header = [0u8; 90];
        false_header[..2].copy_from_slice(b"MZ");
        false_header[60] = 64;
        false_header[64..68].copy_from_slice(b"PE\0\0");
        false_header[68..68 + data.len()].copy_from_slice(data);
        assert!(quick(path, &false_header).is_err());
    }
    #[test]
    fn label_and_target() {
        assert_eq!(assess("example.test", "https://example.test/")["level"], 0);
        assert_eq!(
            assess("https://EXAMPLE.test", "https://example.test:443")["level"],
            0
        );
        assert_eq!(
            assess("https://example.test", "https://example.test/pay")["level"],
            1
        );
        for target in [
            "https://example.test.other.test",
            "https://www.example.test",
            "http://example.test",
            "https://example.test:8000",
        ] {
            assert_eq!(assess("https://example.test", target)["level"], 2)
        }
        assert_eq!(assess("こちら", "https://example.test")["level"], 1);
        assert_eq!(assess("こちら", "https://example.test")["unmatched"], true);
        assert_eq!(
            assess("ｅｘａｍｐｌｅ．ｔｅｓｔ", "https://example.test")["level"],
            0
        );
        assert_eq!(assess("127.0.0.1", "http://127.0.0.1")["level"], 1);
        assert_eq!(registered("a.b.co.jp"), "b.co.jp");
        assert_eq!(registered("a.b.github.io"), "b.github.io");
    }
    #[test]
    fn mixed_labels_and_standalone_domains() {
        for c in ['\u{430}', '\u{3b1}', '\u{13a0}'] {
            let host = format!("ex{c}mple.test");
            let encoded = idna::domain_to_ascii(&host).unwrap();
            for name in [&host, &encoded] {
                assert_eq!(assess(name, &format!("https://{name}"))["level"], 2);
                assert!(
                    inspect_text(&format!("URL: {name}"))
                        .iter()
                        .any(|s| s.contains("混在"))
                );
            }
        }
        for host in ["例えテスト.jp", "通販abc.jp", "abc.пример.test"] {
            assert_ne!(assess(host, &format!("https://{host}"))["level"], 2)
        }
    }
    #[test]
    fn never_authorize_ambiguous_or_non_web_targets() {
        for raw in [
            "file:///local",
            "javascript:void(0)",
            "data:,test",
            "custom:test",
            "//site.test",
            "relative",
            "https://user:pass@example.test",
            "https://@example.test",
            "https://a.test\\x",
            "https://a.test/%0a",
            "https://a.test/\u{202e}",
            "https://xn--.test",
            "https://x..test",
            "https://a.test/%GG",
            "https:///a.test",
        ] {
            assert_eq!(assess("", raw)["level"], 3, "{raw}");
        }
        assert_eq!(
            assess("", "mailto:a@example.test?body=txt")["mail"],
            "a@example.test"
        );
        assert_eq!(assess("", "mailto:a@example.test?body=txt")["level"], 3);
    }
    #[test]
    fn nested_and_limits() {
        let relay = assess(
            "こちら",
            "https://example.safelinks.protection.outlook.com/?url=https%3A%2F%2Fsite.test",
        );
        assert_eq!(relay["nested"][0], "site.test");
        assert!(
            relay["notes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|s| s == "メール保護サービスの経由リンク")
        );
        assert!(!inspect_text("URL：exаmple．test").is_empty());
        let r = assess(
            "example.test",
            "https://example.test/?url=https%253A%252F%252Fother.test",
        );
        assert_eq!(r["level"], 2);
        assert_eq!(r["nested"][0], "other.test");
        let r = assess(
            "",
            "https://example.test/?a=https://1.test/?a=https://2.test/?a=https://3.test/?a=https://4.test/?a=https://5.test/",
        );
        assert_eq!(r["level"], 3);
        assert_eq!(
            assess("", &format!("https://example.test/{}", "a".repeat(8200)))["level"],
            3
        );
    }
    #[test]
    fn safety_latency_samples() {
        let data = vec![b'X'; 4 * 1024 * 1024];
        let mut bytes = data;
        bytes[..8].copy_from_slice(b"%PDF-1.7");
        let end = bytes.len();
        bytes[end - 5..].copy_from_slice(b"%%EOF");
        let mut check = vec![];
        let mut click = vec![];
        for _ in 0..100 {
            let start = std::time::Instant::now();
            assert!(
                quick(Path::new("sample.pdf"), std::hint::black_box(&bytes))
                    .unwrap()
                    .is_empty()
            );
            check.push(start.elapsed().as_micros());
            let start = std::time::Instant::now();
            assert_eq!(
                assess(
                    "example.test",
                    "https://example.test/?url=https%253A%252F%252Fother.test"
                )["level"],
                2
            );
            click.push(start.elapsed().as_micros());
        }
        check.sort();
        click.sort();
        eprintln!(
            "100 runs us / quick median {} p95 {} / URL median {} p95 {}",
            check[49], check[94], click[49], click[94]
        );
    }
}
