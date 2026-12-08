//! Secret detection for text and OCR'd pixels (S3).
//!
//! The same rules mask window titles, OCR output and image regions sent
//! to agents. Checksums (Luhn, IBAN mod-97) cut false positives on
//! card-like and IBAN-like numbers; a git hash matches no rule.

use pixtray_core::RedactConfig;
use regex::Regex;

/// One detection rule.
struct Rule {
    kind: String,
    re: Regex,
    check: fn(&str) -> bool,
}

fn always(_: &str) -> bool {
    true
}

/// Luhn checksum over the digits of `s` (13-19 digits).
pub fn luhn(s: &str) -> bool {
    let digits: Vec<u32> = s.chars().filter_map(|c| c.to_digit(10)).collect();
    if !(13..=19).contains(&digits.len()) {
        return false;
    }
    let sum: u32 = digits
        .iter()
        .rev()
        .enumerate()
        .map(|(i, &d)| {
            if i % 2 == 1 {
                let x = d * 2;
                if x > 9 { x - 9 } else { x }
            } else {
                d
            }
        })
        .sum();
    sum.is_multiple_of(10)
}

/// IBAN mod-97 check.
pub fn iban_ok(s: &str) -> bool {
    let c: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if c.len() < 15 || c.len() > 34 {
        return false;
    }
    let (head, tail) = c.split_at(4);
    let mut rem: u32 = 0;
    for ch in tail.chars().chain(head.chars()) {
        let v = match ch {
            '0'..='9' => ch.to_digit(10),
            'A'..='Z' => Some(u32::from(ch) - u32::from('A') + 10),
            _ => None,
        };
        let Some(v) = v else {
            return false;
        };
        for d in v.to_string().chars().filter_map(|d| d.to_digit(10)) {
            rem = (rem * 10 + d) % 97;
        }
    }
    rem == 1
}

/// A secret found in a string: byte range + rule kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    /// Byte range in the input.
    pub range: std::ops::Range<usize>,
    /// Rule name (`github_token`, `card`, ...).
    pub kind: String,
}

/// Compiled redaction rules.
pub struct Redactor {
    rules: Vec<Rule>,
    exceptions: Vec<String>,
}

impl std::fmt::Debug for Redactor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Redactor")
            .field("rules", &self.rules.len())
            .finish_non_exhaustive()
    }
}

const BUILTIN: &[(&str, &str)] = &[
    ("private_key", r"-----BEGIN [A-Z ]*PRIVATE KEY-----"),
    (
        "openai_key",
        r"\bsk-(?:proj-|ant-[a-z0-9]+-)?[A-Za-z0-9_\-]{20,}",
    ),
    ("github_token", r"\bgh[pousr]_[A-Za-z0-9]{30,}"),
    ("github_pat", r"\bgithub_pat_[A-Za-z0-9_]{22,}"),
    ("notion_token", r"\b(?:ntn|secret)_[A-Za-z0-9]{30,}"),
    ("slack_token", r"\bxox[baprs]-[A-Za-z0-9-]{10,}"),
    ("aws_key", r"\b(?:AKIA|ASIA)[0-9A-Z]{16}\b"),
    ("google_key", r"\bAIza[0-9A-Za-z_\-]{35}"),
    ("stripe_key", r"\b[rs]k_(?:live|test)_[0-9A-Za-z]{16,}"),
    (
        "jwt",
        r"\beyJ[A-Za-z0-9_-]{8,}\.eyJ[A-Za-z0-9_-]{8,}\.[A-Za-z0-9_-]{8,}",
    ),
    (
        "assignment",
        r"(?i)\b(?:password|passwd|pwd|mot de passe|secret|token|api[_-]?key|access[_-]?key)\s*[:=]\s*[^\s,;]{6,}",
    ),
];

impl Redactor {
    /// Compile built-in + configured rules.
    pub fn new(cfg: &RedactConfig) -> Result<Self, String> {
        let mut rules = Vec::new();
        for (kind, pat) in BUILTIN {
            rules.push(Rule {
                kind: (*kind).into(),
                re: Regex::new(pat).map_err(|e| format!("{kind}: {e}"))?,
                check: always,
            });
        }
        rules.push(Rule {
            kind: "iban".into(),
            re: Regex::new(r"\b[A-Z]{2}\d{2}(?: ?[A-Z0-9]{4}){2,7}(?: ?[A-Z0-9]{1,4})?\b")
                .map_err(|e| e.to_string())?,
            check: iban_ok,
        });
        rules.push(Rule {
            kind: "card".into(),
            re: Regex::new(r"\b\d(?:[ -]?\d){12,18}\b").map_err(|e| e.to_string())?,
            check: luhn,
        });
        if cfg.emails {
            rules.push(Rule {
                kind: "email".into(),
                re: Regex::new(r"\b[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b")
                    .map_err(|e| e.to_string())?,
                check: always,
            });
        }
        for (i, p) in cfg.patterns.iter().enumerate() {
            rules.push(Rule {
                kind: format!("custom_{i}"),
                re: Regex::new(p).map_err(|e| format!("pattern {p:?}: {e}"))?,
                check: always,
            });
        }
        Ok(Self {
            rules,
            exceptions: cfg.exceptions.clone(),
        })
    }

    /// Every secret in `text`, merged when overlapping.
    pub fn find(&self, text: &str) -> Vec<Hit> {
        let mut hits: Vec<Hit> = Vec::new();
        for r in &self.rules {
            for m in r.re.find_iter(text) {
                let s = m.as_str();
                if !(r.check)(s) || self.exceptions.iter().any(|e| s.contains(e.as_str())) {
                    continue;
                }
                hits.push(Hit {
                    range: m.range(),
                    kind: r.kind.clone(),
                });
            }
        }
        hits.sort_by_key(|h| h.range.start);
        let mut merged: Vec<Hit> = Vec::new();
        for h in hits {
            match merged.last_mut() {
                Some(last) if h.range.start < last.range.end => {
                    last.range.end = last.range.end.max(h.range.end);
                }
                _ => merged.push(h),
            }
        }
        merged
    }

    /// Replace secrets with `[redacted:<kind>]`; returns the kinds found.
    pub fn redact_text(&self, text: &str) -> (String, Vec<String>) {
        let hits = self.find(text);
        if hits.is_empty() {
            return (text.to_string(), Vec::new());
        }
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        let mut kinds = Vec::new();
        for h in hits {
            out.push_str(&text[last..h.range.start]);
            out.push_str("[redacted:");
            out.push_str(&h.kind);
            out.push(']');
            last = h.range.end;
            kinds.push(h.kind);
        }
        out.push_str(&text[last..]);
        (out, kinds)
    }

    /// Map secrets found in OCR lines to pixel boxes: the union of the
    /// words each hit overlaps.
    pub fn boxes(&self, lines: &[OcrLine]) -> Vec<(String, BoxF)> {
        let mut out = Vec::new();
        for line in lines {
            // Rebuild the line text and remember each word's byte span.
            let mut text = String::new();
            let mut spans = Vec::with_capacity(line.words.len());
            for (i, w) in line.words.iter().enumerate() {
                if i > 0 {
                    text.push(' ');
                }
                let start = text.len();
                text.push_str(&w.text);
                spans.push(start..text.len());
            }
            // OCR-specific heuristics: OCR mangles random tokens (drops
            // `_`, swaps O/0), so exact regexes miss them. Mask any
            // token-like word, and the word after a secret keyword.
            for (i, w) in line.words.iter().enumerate() {
                if token_like(&w.text) {
                    out.push(("token_like".into(), w.rect));
                }
                if is_secret_keyword(&w.text)
                    && let Some(next) = line.words.get(i + 1)
                    && next.text.len() >= 4
                    && !self
                        .exceptions
                        .iter()
                        .any(|e| next.text.contains(e.as_str()))
                {
                    out.push(("assignment".into(), w.rect.union(&next.rect)));
                }
            }
            for hit in self.find(&text) {
                let mut acc: Option<BoxF> = None;
                for (span, w) in spans.iter().zip(&line.words) {
                    if span.start < hit.range.end && hit.range.start < span.end {
                        acc = Some(acc.map_or(w.rect, |a| a.union(&w.rect)));
                    }
                }
                if let Some(b) = acc {
                    out.push((hit.kind, b));
                }
            }
        }
        out
    }
}

/// Known secret prefixes, matched case-insensitively on OCR words.
const PREFIXES: &[&str] = &[
    "ghp",
    "gho",
    "ghu",
    "ghs",
    "ghr",
    "github_pat",
    "sk-",
    "sk_",
    "rk_",
    "xox",
    "akia",
    "asia",
    "aiza",
    "eyj",
    "ntn_",
    "secret_",
];

/// OCR word that looks like a credential: a known prefix followed by a
/// long tail, or a long run mixing letters and digits.
fn token_like(word: &str) -> bool {
    let w = word.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-');
    let lower = w.to_lowercase();
    if w.len() >= 16 && PREFIXES.iter().any(|p| lower.starts_with(p)) {
        return true;
    }
    let alnum = w.chars().filter(char::is_ascii_alphanumeric).count();
    let digits = w.chars().filter(char::is_ascii_digit).count();
    let letters = alnum - digits;
    // Paths and URLs are not tokens.
    let structured = w.contains(['/', '\\', '.', ':']);
    alnum >= 20 && digits >= 2 && letters >= 4 && !structured
}

/// `token`, `password:`, `api_key=` ... as a standalone OCR word.
fn is_secret_keyword(word: &str) -> bool {
    let w = word
        .trim_end_matches([':', '='])
        .to_lowercase()
        .replace(['-', '_'], "");
    matches!(
        w.as_str(),
        "token" | "password" | "passwd" | "pwd" | "secret" | "apikey" | "accesskey" | "motdepasse"
    )
}

/// Float box `(x, y, w, h)` in image pixels.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct BoxF {
    /// Left.
    pub x: f32,
    /// Top.
    pub y: f32,
    /// Width.
    pub w: f32,
    /// Height.
    pub h: f32,
}

impl BoxF {
    /// Smallest box covering both.
    #[must_use]
    pub fn union(&self, o: &BoxF) -> BoxF {
        let x = self.x.min(o.x);
        let y = self.y.min(o.y);
        BoxF {
            x,
            y,
            w: (self.x + self.w).max(o.x + o.w) - x,
            h: (self.y + self.h).max(o.y + o.h) - y,
        }
    }

    /// Grow by `d` pixels each side.
    #[must_use]
    pub fn inflate(&self, d: f32) -> BoxF {
        BoxF {
            x: self.x - d,
            y: self.y - d,
            w: self.w + 2.0 * d,
            h: self.h + 2.0 * d,
        }
    }
}

/// One recognised word.
#[derive(Debug, Clone, PartialEq)]
pub struct OcrWord {
    /// Text.
    pub text: String,
    /// Bounds in image pixels.
    pub rect: BoxF,
}

/// One recognised line.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct OcrLine {
    /// Words left to right.
    pub words: Vec<OcrWord>,
}

impl OcrLine {
    /// The line's text (words joined by spaces).
    #[must_use]
    pub fn text(&self) -> String {
        self.words
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Union of the word boxes.
    #[must_use]
    pub fn bbox(&self) -> BoxF {
        let mut it = self.words.iter().map(|w| w.rect);
        let Some(first) = it.next() else {
            return BoxF {
                x: 0.0,
                y: 0.0,
                w: 0.0,
                h: 0.0,
            };
        };
        let (mut l, mut t, mut r, mut b) = (first.x, first.y, first.x + first.w, first.y + first.h);
        for x in it {
            l = l.min(x.x);
            t = t.min(x.y);
            r = r.max(x.x + x.w);
            b = b.max(x.y + x.h);
        }
        BoxF {
            x: l,
            y: t,
            w: r - l,
            h: b - t,
        }
    }
}

/// Drop lines read twice (OCR tiles overlap): same text, overlapping box.
#[must_use]
pub fn dedupe_lines(lines: Vec<OcrLine>) -> Vec<OcrLine> {
    let mut out: Vec<OcrLine> = Vec::with_capacity(lines.len());
    for l in lines {
        let (t, b) = (l.text(), l.bbox());
        let dup = out.iter().any(|o| {
            let ob = o.bbox();
            o.text() == t
                && b.x < ob.x + ob.w
                && ob.x < b.x + b.w
                && b.y < ob.y + ob.h
                && ob.y < b.y + b.h
        });
        if !dup {
            out.push(l);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupes_lines_from_overlapping_tiles() {
        let line = |x: f32, text: &str| OcrLine {
            words: vec![OcrWord {
                text: text.into(),
                rect: BoxF {
                    x,
                    y: 10.0,
                    w: 50.0,
                    h: 12.0,
                },
            }],
        };
        let out = dedupe_lines(vec![
            line(0.0, "hello"),
            line(4.0, "hello"),
            line(300.0, "hello"),
            line(0.0, "other"),
        ]);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].text(), "hello");
        assert!((out[0].bbox().w - 50.0).abs() < f32::EPSILON);
    }

    fn r() -> Redactor {
        Redactor::new(&RedactConfig::default()).expect("rules")
    }

    /// 30 secret samples (S3 acceptance: 100 % masked).
    const SECRETS: &[&str] = &[
        "sk-proj-AbCdEfGhIjKlMnOpQrStUvWxYz0123456789",
        "sk-ant-api03-AbCdEfGhIjKlMnOpQrStUvWxYz0123",
        "sk-AbCdEfGhIjKlMnOpQrStUvWx1234",
        "ghp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij",
        "gho_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghij",
        "github_pat_11ABCDEFG0123456789_abcdefghijklmnopqrstu",
        "ntn_1234567890abcdefghijABCDEFGHIJ1234567890",
        "secret_ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abc",
        "xoxb-123456789012-123456789012-AbCdEfGhIjKl",
        "xoxp-1234-5678-abcdefabcdef",
        concat!("AKIA", "IOSFODNN7EXAMPLE"),
        concat!("ASIA", "ABCDEFGHIJKLMNOP"),
        concat!("AIza", "SyA1234567890abcdefghijklmnopqrstuv"),
        concat!("sk_live_", "4eC39HqLyjWDarjtT1zdp7dc"),
        concat!("rk_test_", "4eC39HqLyjWDarjtT1zdp7dc"),
        "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
        "-----BEGIN RSA PRIVATE KEY-----",
        "-----BEGIN OPENSSH PRIVATE KEY-----",
        "password=hunter2hunter2",
        "Password: S3cr3t!Pass",
        "mot de passe : azerty123",
        "api_key=abcdef123456",
        "token=9f8e7d6c5b4a",
        "ACCESS_KEY: QWERTY123456",
        "FR76 3000 6000 0112 3456 7890 189",
        "DE89370400440532013000",
        "GB82 WEST 1234 5698 7654 32",
        "4111 1111 1111 1111",
        "5500-0000-0000-0004",
        "378282246310005",
    ];

    #[test]
    fn masks_all_thirty_secrets() {
        let r = r();
        for s in SECRETS {
            let line = format!("before {s} after");
            let (out, kinds) = r.redact_text(&line);
            assert!(!kinds.is_empty(), "not masked: {s}");
            assert!(!out.contains(s), "leaked: {out}");
            assert!(
                out.starts_with("before ") && out.ends_with(" after"),
                "{out}"
            );
        }
    }

    #[test]
    fn ordinary_text_is_untouched() {
        let r = r();
        for s in [
            "commit 9fceb02d0ae598e95dc970b74767f19372d61af8",
            "Build #1234 passed in 12.5 s",
            "Phone 06 12 34 56 78",
            "Order 1234567890123 shipped",
            "C:\\Users\\LasFar\\Documents\\_Dev\\PixTray",
            "fn main() { println!(\"hello\"); }",
            "user@example.com wrote",
        ] {
            assert!(
                r.find(s).is_empty(),
                "false positive on {s}: {:?}",
                r.find(s)
            );
        }
    }

    #[test]
    fn emails_and_exceptions_are_configurable() {
        let cfg = RedactConfig {
            emails: true,
            exceptions: vec![concat!("AKIA", "IOSFODNN7EXAMPLE").into()],
            ..RedactConfig::default()
        };
        let r = Redactor::new(&cfg).expect("rules");
        assert_eq!(r.find("mail user@example.com").len(), 1);
        assert!(r.find(concat!("AKIA", "IOSFODNN7EXAMPLE")).is_empty());
    }

    #[test]
    fn checksums() {
        assert!(luhn("4111111111111111"));
        assert!(!luhn("4111111111111112"));
        assert!(iban_ok("FR7630006000011234567890189"));
        assert!(!iban_ok("FR7630006000011234567890188"));
    }

    #[test]
    fn ocr_heuristics_catch_mangled_tokens() {
        assert!(token_like("KLMNOPQRSTUVWXYZ0123456789"));
        assert!(token_like("ghpABCDEFGHIJKLMNOPQRS"));
        assert!(!token_like("9fceb02d0ae598e95dc970b74767f19372d61af8x/y"));
        assert!(!token_like("Configuration"));
        assert!(!token_like(r"C:\Users\LasFar\Documents2024\file12"));
        assert!(is_secret_keyword("TOKEN"));
        assert!(is_secret_keyword("Api_Key:"));
        assert!(!is_secret_keyword("tokens"));
    }

    #[test]
    fn ocr_words_map_to_boxes() {
        let w = |t: &str, x: f32| OcrWord {
            text: t.into(),
            rect: BoxF {
                x,
                y: 10.0,
                w: 40.0,
                h: 12.0,
            },
        };
        let lines = vec![OcrLine {
            words: vec![
                w("token", 0.0),
                w("=", 45.0),
                w("abc123456", 60.0),
                w("ok", 120.0),
            ],
        }];
        let boxes = r().boxes(&lines);
        assert_eq!(boxes.len(), 1);
        let b = boxes[0].1;
        assert_eq!((b.x, b.w), (0.0, 100.0));
    }
}
