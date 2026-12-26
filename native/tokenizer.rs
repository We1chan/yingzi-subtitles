//! Qwen byte-level BPE. Prompts are assembled from token IDs so context
//! containing a control-token spelling cannot add another audio placeholder.
use anyhow::{ensure, Context, Result};
use regex::Regex;
use serde_json::{json, Value};
use std::{collections::HashMap, fs, path::Path};
use unicode_normalization::UnicodeNormalization;

const START: u32 = 151669;
const AUDIO: u32 = 151676;
const END: u32 = 151670;
const TIMESTAMP: u32 = 151705;

pub struct Tokenizer {
    pattern: Regex,
    bytes: [u32; 256],
    merges: HashMap<(u32, u32), (usize, u32)>,
    tokens: HashMap<u32, Vec<u8>>,
}
impl Tokenizer {
    pub fn load(dir: &Path) -> Result<Self> {
        let vocab: HashMap<String, u32> =
            serde_json::from_slice(&fs::read(dir.join("vocab.json"))?)?;
        let mut bytes = [0; 256];
        let mut extra = 256;
        let mut inverse = HashMap::new();
        for (n, id) in bytes.iter_mut().enumerate() {
            let c = match n {
                33..=126 | 161..=172 | 174..=255 => n as u32,
                _ => {
                    extra += 1;
                    extra - 1
                }
            };
            let ch = char::from_u32(c).unwrap();
            *id = *vocab.get(&ch.to_string()).context("不完整的字节词表")?;
            inverse.insert(ch, n as u8);
        }
        let mut merges = HashMap::new();
        for (rank, line) in fs::read_to_string(dir.join("merges.txt"))?
            .lines()
            .skip(1)
            .enumerate()
        {
            let (l, r) = line.split_once(' ').context("无效的 BPE 合并规则")?;
            let id = |s: &str| vocab.get(s).copied().context("合并规则和词表不匹配");
            merges.insert((id(l)?, id(r)?), (rank, id(&format!("{l}{r}"))?));
        }
        let mut tokens = HashMap::new();
        for (s, id) in vocab {
            let raw: Option<Vec<_>> = s.chars().map(|ch| inverse.get(&ch).copied()).collect();
            tokens.insert(id, raw.context("无效的字节词表")?);
        }
        tokens.insert(151704, b"<asr_text>".to_vec());
        let pattern = Regex::new(
            r"(?i:'s|'t|'re|'ve|'m|'ll|'d)|[^\r\n\p{L}\p{N}]?\p{L}+|\p{N}| ?[^\s\p{L}\p{N}]+[\r\n]*|\s*[\r\n]+|\s+",
        )?;
        Ok(Self {
            bytes,
            tokens,
            merges,
            pattern,
        })
    }

    fn encode(&self, input: &str, out: &mut Vec<u32>) {
        let text: String = input.nfc().collect();
        let mut rest = text.as_str();
        while let Some(piece) = self.pattern.find(rest) {
            let mut n = piece.end();
            // Qwen's trailing-space lookahead leaves one space for the next word.
            if n < rest.len()
                && piece.as_str().ends_with(' ')
                && n > 1
                && piece.as_str().chars().all(char::is_whitespace)
            {
                n -= 1;
            }
            let mut symbols: Vec<_> = rest[..n].bytes().map(|b| self.bytes[b as usize]).collect();
            rest = &rest[n..];
            while let Some((_, i, id)) = symbols
                .windows(2)
                .enumerate()
                .filter_map(|(i, p)| {
                    self.merges
                        .get(&(p[0], p[1]))
                        .map(|&(rank, id)| (rank, i, id))
                })
                .min()
            {
                symbols[i] = id;
                symbols.remove(i + 1);
            }
            out.extend(symbols);
        }
    }

    pub fn prompt(&self, context: &str, language: &str) -> Result<Vec<u32>> {
        ensure!(
            context.len() <= 8192 && language.len() <= 64,
            "识别上下文或语言过长"
        );
        let mut ids = vec![151644];
        self.encode(&format!("system\n{context}"), &mut ids);
        ids.extend([
            151645, 198, 151644, 872, 198, START, AUDIO, END, 151645, 198, 151644, 77091, 198,
        ]);
        if !language.is_empty() {
            self.encode(&format!("language {language}"), &mut ids);
            ids.push(151704);
        }
        Ok(ids)
    }

    pub fn align_tokens(&self, words: &[String]) -> Vec<u32> {
        let mut ids = vec![START, AUDIO, END];
        for w in words {
            self.encode(w, &mut ids);
            ids.extend([TIMESTAMP, TIMESTAMP]);
        }
        ids
    }

    pub fn transcript(&self, ids: &[u32], forced: &str) -> Value {
        let raw: Vec<u8> = ids
            .iter()
            .filter_map(|i| self.tokens.get(i))
            .flatten()
            .copied()
            .collect();
        let raw = trim_repeats(&String::from_utf8_lossy(&raw));
        let mut text = raw.trim();
        let mut language = forced;
        if language.is_empty() {
            if let Some((tag, s)) = text.split_once("<asr_text>") {
                text = s.trim();
                language = tag
                    .lines()
                    .find_map(|l| l.trim().strip_prefix("language "))
                    .unwrap_or("")
                    .trim();
                if language.eq_ignore_ascii_case("none") {
                    language = "";
                }
            }
        }
        json!({"text":text,"language":language})
    }
}

fn trim_repeats(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut output = String::new();
    let mut remaining = chars.as_slice();
    while !remaining.is_empty() {
        let mut take = 1;
        let mut skip = 1;
        for width in 1..=20.min(remaining.len() / 20) {
            let pattern = &remaining[..width];
            let repeats = remaining
                .chunks_exact(width)
                .take_while(|&s| s == pattern)
                .count();
            if repeats >= 20 && (width > 1 || repeats > 20) {
                take = width;
                skip = width * repeats;
                break;
            }
        }
        output.extend(&remaining[..take]);
        remaining = &remaining[skip..];
    }
    output
}

pub fn words(text: &str, language: &str) -> Vec<String> {
    let mut words = Vec::new();
    let japanese = language.eq_ignore_ascii_case("japanese");
    for part in text.split_whitespace() {
        let mut word = String::new();
        for c in part.chars().filter(|c| c.is_alphanumeric() || *c == '\'') {
            let ideograph = matches!(c as u32,0x3400..=0x4dbf|0x4e00..=0x9fff|0xf900..=0xfaff|0x20000..=0x2ceaf);
            if ideograph || (japanese && matches!(c as u32,0x3040..=0x30ff|0xff66..=0xff9f)) {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                words.push(c.to_string());
            } else {
                word.push(c);
            }
        }
        if !word.is_empty() {
            words.push(word);
        }
    }
    words
}

// Keep the earliest longest nondecreasing subsequence. Short outliers snap
// to the nearer valid timestamp. Longer gaps interpolate in milliseconds.
pub fn align(words: Vec<String>, mut ms: Vec<u32>) -> Result<Vec<Value>> {
    ensure!(ms.len() == 2 * words.len(), "时间戳个数不匹配");
    let n = ms.len();
    let mut len = vec![1; n];
    let mut prev = vec![None; n];
    let mut best = None;
    for i in 0..n {
        for j in 0..i {
            if ms[j] <= ms[i] && len[j] + 1 > len[i] {
                len[i] = len[j] + 1;
                prev[i] = Some(j);
            }
        }
        if best.is_none_or(|k| len[i] > len[k]) {
            best = Some(i);
        }
    }
    let mut good = vec![false; n];
    while let Some(i) = best {
        good[i] = true;
        best = prev[i];
    }
    let mut i = 0;
    while i < n {
        if good[i] {
            i += 1;
            continue;
        }
        let start = i;
        while i < n && !good[i] {
            i += 1;
        }
        for j in start..i {
            ms[j] = if start == 0 {
                ms[i]
            } else if i == n {
                ms[start - 1]
            } else if i - start <= 2 {
                if j - start < i - j {
                    ms[start - 1]
                } else {
                    ms[i]
                }
            } else {
                ms[start - 1]
                    + (ms[i] - ms[start - 1]) * (j - start + 1) as u32 / (i - start + 1) as u32
            };
        }
    }
    Ok(words
        .into_iter()
        .zip(ms.as_chunks::<2>().0)
        .map(|(text, t)| {
            json!({
                "text":text, "start_time":t[0] as f64/1000., "end_time":t[1] as f64/1000.
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn units_and_times() -> Result<()> {
        let w = words("我说 Don't， stop!", "Chinese");
        assert_eq!(w, ["我", "说", "Don't", "stop"]);
        assert_eq!(words("こんにちは！", "Japanese").len(), 5);
        assert_eq!(words("Don't，stop!", "English"), ["Don'tstop"]);
        let rows = align(w, vec![0, 80, 160, 900, 320, 400, 480, 560])?;
        assert_eq!(rows[1]["end_time"], 0.16);
        assert_eq!(trim_repeats(&"abc".repeat(30)), "abc");
        assert!(align(vec!["x".into()], vec![]).is_err());
        Ok(())
    }
}
