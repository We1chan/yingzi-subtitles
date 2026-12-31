use crate::doc::*;
use anyhow::{ensure, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::HashMap, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;
use unicode_width::UnicodeWidthStr;

mod chinese;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Record {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub language: String,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Word {
    pub text: String,
    pub start_time: f64,
    pub end_time: f64,
}
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub version: u32,
    pub fingerprint: Value,
    pub duration: f64,
    pub audio_size: u64,
    pub spans: Vec<(f64, f64)>,
    pub records: Vec<Option<Record>>,
    pub alignments: Vec<Option<Vec<Word>>>,
    pub recognition_complete: bool,
    pub aligned_complete: bool,
    /// Segments whose timestamps were derived from text length.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub estimated: Vec<usize>,
}
/// Punctuation and symbols alone cannot be aligned and do not form a subtitle.
pub fn spoken(s: &str) -> bool {
    s.chars().any(char::is_alphanumeric)
}
pub fn guess(s: &str) -> &'static str {
    if s.chars().any(|c| ('ぁ'..='ヿ').contains(&c)) {
        "Japanese"
    } else if s.chars().any(|c| ('一'..='鿿').contains(&c)) {
        "Chinese"
    } else {
        "English"
    }
}
fn normalized(s: &str) -> (Vec<char>, Vec<usize>) {
    let mut chars = Vec::new();
    let mut ends = Vec::new();
    // Alignment units only keep letters and digits. Filter before NFKC, which
    // would otherwise turn symbols such as ℃ or ™ into unmatched letters.
    for (offset, c) in s
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric() || *c == '\'')
    {
        for v in std::iter::once(c)
            .nfkc()
            .filter(|x| x.is_alphanumeric() || *x == '\'')
            .flat_map(char::to_lowercase)
        {
            chars.push(v);
            ends.push(offset + c.len_utf8());
        }
    }
    (chars, ends)
}
fn ending(s: &str, english: bool) -> bool {
    let s = s.trim_end().trim_end_matches([
        '"', '\'', '”', '’', '）', ')', ']', '」', '』', '】', '》', '〉',
    ]);
    if s.ends_with(['。', '！', '？', '!', '?']) {
        return true;
    }
    if !english || !s.ends_with('.') {
        return false;
    }
    let word = s
        .split_whitespace()
        .next_back()
        .unwrap_or("")
        .to_lowercase();
    ![
        "mr.", "mrs.", "ms.", "dr.", "prof.", "jr.", "sr.", "st.", "etc.", "e.g.", "i.e.", "vs.",
    ]
    .contains(&word.as_str())
        && !word
            .trim_end_matches('.')
            .split('.')
            .all(|x| x.len() == 1 && x.chars().all(|c| c.is_ascii_alphabetic()))
}
static PROTECTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\d+(?:[.,．:/_-]\d+)*\s*(?:万元|亿元|小时|分钟|公里|千米|公斤|千克|毫升|个月|元|年|月|日|号|点|分|秒|米|℃|度|岁|个|次|天|周|%|％)|[A-Za-z0-9Ａ-Ｚａ-ｚ０-９]+(?:[.'’:/_%％-][A-Za-z0-9Ａ-Ｚａ-ｚ０-９]+)*|但是|不过|然后|所以|因此|而且|另外|如果|因为|虽然|尽管|否则|接下来|与此同时|也就是说|しかし|そして|だから|それでも|それから|けれども|けれど|だけど|つまり|ところが|そのため").unwrap()
});
fn fixed_breaks(
    text: &str,
    words: &[(usize, f64, f64)],
    lang: &str,
    max_chars: usize,
) -> Vec<usize> {
    let mut result = vec![];
    let mut first = 0;
    while first < words.len() {
        let begin = if first == 0 { 0 } else { words[first - 1].0 };
        let mut last = first;
        let mut soft = None;
        for i in first..words.len() {
            let line = text[begin..words[i].0].trim();
            let count = line.chars().count();
            let elapsed = words[i].2 - words[first].1;
            if i > first && (count > max_chars || elapsed > 6.) {
                if let Some(j) = soft {
                    last = j;
                } else if last > first
                    && ["けれど", "けど"]
                        .iter()
                        .any(|w| text[begin..words[last].0].ends_with(w))
                {
                    last -= 1;
                }
                break;
            }
            last = i;
            if count >= 8 && line.ends_with(['、', '，', ',', ';', '；', ':', '：']) {
                soft = Some(i);
            }
            if i + 1 < words.len() && words[i + 1].1 - words[i].2 > 0.5
                || ending(line, lang == "English") && elapsed >= 0.8
            {
                break;
            }
        }
        if lang == "Japanese"
            && last > first
            && last + 1 < words.len()
            && normalized(text[words[last].0..].trim()).0.len() <= 1
            && !ending(&text[begin..words[last].0], false)
            && text[words[last - 1].0..].trim().chars().count() <= max_chars
            && words[words.len() - 1].2 - words[last].1 <= 6.
            && words[last].1 - words[last - 1].2 <= 0.5
        {
            last -= 1;
        }
        first = last + 1;
        result.push(first);
    }
    result
}
fn breaks(text: &str, words: &[(usize, f64, f64)], lang: &str, fixed: Option<usize>) -> Vec<usize> {
    if let Some(max) = fixed {
        return fixed_breaks(text, words, lang, max);
    }
    let en = lang == "English";
    let n = words.len();
    let at = |i: usize| if i == 0 { 0 } else { words[i - 1].0 };
    let length = |a, b| {
        let s = text[at(a)..at(b)].trim();
        if en {
            s.chars().count() as f64
        } else {
            UnicodeWidthStr::width(s) as f64 / 2.
        }
    };
    let limit = if en { 112. } else { 44. };
    let target = if en { 72. } else { 28. };
    let mut blocked = vec![false; n + 1];
    for m in PROTECTED.find_iter(text) {
        let a = words.partition_point(|w| w.0 <= m.start());
        let b = words.partition_point(|w| w.0 < m.end());
        for j in a..b {
            blocked[j + 1] = true;
        }
    }
    if lang == "Chinese" {
        return chinese::breaks(text, words, &blocked);
    }
    let mut result = vec![];
    let mut first = 0;
    let mut penalties = vec![0.; n + 1];
    let mut clauses = vec![false; n + 1];
    for i in 1..=n {
        let l = text[..at(i)].trim_end();
        let r = text[at(i)..].trim_start();
        let part = text[at(i - 1)..at(i)].trim().to_lowercase();
        let token = part.trim_matches(['"', '\'', '“', '”', '‘', '’', '(', ')', '[', ']']);
        let next = if i < n {
            text[at(i)..at(i + 1)]
                .trim()
                .trim_end_matches(['。', '！', '？', '!', '?', '、', '，', ','])
        } else {
            ""
        };
        let gap = if i < n {
            words[i].1 - words[i - 1].2
        } else {
            0.
        };
        let end = ending(l, en);
        let stripped = l.trim_end_matches([
            '"', '\'', '”', '’', '）', ')', ']', '」', '』', '】', '》', '〉',
        ]);
        let comma = stripped.ends_with(['、', '，', ',', ';', '；', ':', '：']);
        let weak = |w: &str| {
            "a an the this that these those my your his her its our their to of in on at by for from with into over under not very more most and or if because although would could should must can will shall is are was were be been being have has had do does did each every any some all both either neither many much few several multiple i you he she it we they".split_whitespace().any(|s|s==w)
        };
        let jp = lang == "Japanese";
        let suffix = jp
            && [
                "は",
                "が",
                "を",
                "に",
                "へ",
                "と",
                "も",
                "で",
                "の",
                "ね",
                "よ",
                "から",
                "まで",
                "より",
                "だけ",
                "って",
                "です",
                "ます",
                "た",
                "て",
                "ない",
                "たい",
                "でした",
                "ません",
            ]
            .contains(&next);
        let particle = jp && ["は", "が", "を", "に", "へ", "の", "と"].contains(&token);
        let dep = suffix
            || particle
            || en && weak(token.trim_end_matches(['.', ',', ';', ':', '!', '?']));
        let starters: &[&str] = match lang {
            "English" => &[
                "but ",
                "because ",
                "although ",
                "however ",
                "therefore ",
                "so ",
                "while ",
                "unless ",
                "then ",
                "and ",
            ],
            "Japanese" => &[
                "しかし",
                "そして",
                "だから",
                "それでも",
                "それから",
                "けれども",
                "けれど",
                "だけど",
                "つまり",
                "ところが",
                "そのため",
            ],
            _ => &[],
        };
        let right = r.chars().take(32).collect::<String>().to_ascii_lowercase();
        clauses[i] = comma || starters.iter().any(|s| right.starts_with(s));
        let mut cost: f64 = if end {
            0.
        } else if comma {
            1.5
        } else if clauses[i] || gap >= 0.3 {
            2.
        } else if gap >= 0.15 {
            4.
        } else {
            8.
        };
        if !end && !comma {
            if en
                && (weak(token)
                    || ["dr", "mr", "mrs", "ms", "prof"].contains(&token.trim_end_matches('.')))
            {
                cost += 12.;
            }
            if suffix {
                cost += 16.;
            }
            if particle {
                cost += 6.;
            }
            if jp
                && !suffix
                && ["です", "ます", "でした", "ません", "だった", "ください"]
                    .iter()
                    .any(|s| stripped.ends_with(s))
            {
                cost = cost.min(2.);
                clauses[i] = true;
            }
        }
        penalties[i] = cost;
        if i < n && gap < 2. && (blocked[i] || (!end && (gap < 1. || dep))) {
            continue;
        }
        let duration = words[i - 1].2 - words[first].1;
        if length(first, i) <= limit && duration <= if end { 8. } else { 6. } {
            result.push(i);
            first = i;
            continue;
        }
        // Shortest path over valid word boundaries. A protected number may exceed the width.
        let mut costs = vec![f64::INFINITY; i - first + 1];
        costs[0] = 0.;
        let mut prev = vec![0; i - first + 1];
        let strong = (first + 1..i).any(|j| clauses[j] && !blocked[j]);
        let mut starts = vec![first];
        for b in first + 1..=i {
            if b < i && blocked[b] {
                continue;
            }
            for (k, &a) in starts.iter().rev().enumerate() {
                let t = (words[b - 1].2 - words[a].1).max(0.001);
                let len = length(a, b);
                if k > 0 && (t > 6. || len > limit) {
                    break;
                }
                let mut cost = costs[a - first]
                    + 3.
                    + 2. * (len / target).powi(2)
                    + 12. * (1. - t).max(0.).powi(2)
                    + 0.6 * ((if en { 12. } else { 5. }) - len).max(0.)
                    + (t - 5.).max(0.).powi(2);
                if b < i {
                    cost += penalties[b] + if strong && !clauses[b] { 8. } else { 0. };
                }
                if cost < costs[b - first] {
                    costs[b - first] = cost;
                    prev[b - first] = a;
                }
            }
            starts.push(b);
        }
        let mut rev = vec![];
        let mut stop = i;
        while stop > first {
            rev.push(stop);
            stop = prev[stop - first];
        }
        result.extend(rev.into_iter().rev());
        first = i;
    }
    result
}
fn flush(
    out: &mut Vec<Cue>,
    s: &str,
    w: &[Word],
    language: &str,
    fixed: Option<usize>,
) -> Result<()> {
    if s.trim().is_empty() {
        return Ok(());
    }
    let (chars, pos) = normalized(s);
    let mut cursor = 0;
    let mut b = Vec::new();
    for word in w {
        let token = normalized(&word.text).0;
        if token.is_empty() {
            continue;
        }
        let start = (cursor..=cursor + 4)
            .find(|i| chars.get(*i..*i + token.len()) == Some(&token))
            .context("对齐结果与文字不符，请检查片段")?;
        cursor = start + token.len();
        let mut offset = pos[cursor - 1];
        for c in s[offset..].chars() {
            if language == "Chinese"
                && fixed.is_none()
                && cursor < chars.len()
                && "“‘（【《〈「『".contains(c)
            {
                break;
            }
            if !normalized(&c.to_string()).0.is_empty() {
                break;
            }
            offset += c.len_utf8();
        }
        b.push((offset, word.start_time, word.end_time));
    }
    ensure!(
        !b.is_empty() && cursor == chars.len(),
        "时间轴未覆盖完整原文"
    );
    let mut from = 0;
    let block = out.len();
    for to in breaks(s, &b, language, fixed) {
        let line = s[if from == 0 { 0 } else { b[from - 1].0 }..b[to - 1].0].trim();
        let t = b[from].1.max(0.);
        let mut x = Cue::new(t, b[to - 1].2.max(t + 0.08), line, language);
        if let Some(p) = out.last_mut() {
            if block > 0 && from == 0 && x.start < p.end {
                x.start = p.end;
                x.end = x.end.max(x.start + 0.001);
            } else if x.start < p.end {
                p.end = x.start.max(p.start + 0.001);
                x.start = p.end;
                x.end = x.end.max(x.start + 0.001);
            }
        }
        out.push(x);
        from = to;
    }
    Ok(())
}
pub fn segment(state: &State, options: &Value) -> Result<Vec<Cue>> {
    let fixed = (text(options, "segmentation_mode") == "fixed")
        .then(|| number(options, "max_chars", 30.) as usize);
    let mut lang = "";
    let mut end = 0.;
    let mut out = Vec::new();
    let mut s = String::new();
    let mut w = vec![];
    ensure!(
        state.records.len() == state.alignments.len(),
        "对齐缓存不完整"
    );
    for (r, a) in state.records.iter().zip(&state.alignments) {
        let r = r.as_ref().context("仍有片段未识别")?;
        if fixed.is_some()
            || lang != r.language
            || r.start - end >= 2.
            || (ending(&s, lang == "English") && !(lang == "Chinese" && chinese::unfinished(&s)))
            || !spoken(&r.text)
        {
            flush(&mut out, &s, &w, lang, fixed)?;
            s.clear();
            w.clear();
        }
        if !spoken(&r.text) {
            continue;
        }
        let a = a
            .as_ref()
            .filter(|v| !v.is_empty())
            .context("片段缺少时间戳")?;
        lang = &r.language;
        end = r.end;
        if !s.is_empty() && lang == "English" {
            s.push(' ')
        }
        s.push_str(r.text.trim());
        for t in a {
            w.push(Word {
                text: t.text.clone(),
                start_time: r.start + t.start_time.clamp(0., (r.end - r.start - 0.08).max(0.)),
                end_time: r.start + t.end_time.clamp(0., (r.end - r.start).max(0.)),
            });
        }
    }
    flush(&mut out, &s, &w, lang, fixed)?;
    ensure!(!out.is_empty(), "未识别出有效文字");
    validate(&out)?;
    for r in state
        .estimated
        .iter()
        .filter_map(|&i| state.records.get(i)?.as_ref())
    {
        for c in &mut out {
            c.estimated |= c.start < r.end && c.end > r.start;
        }
    }
    if fixed.is_none() {
        // Let short reactions linger in available silence, never into the next cue.
        let mut next = ms(state.duration);
        for cue in out.iter_mut().rev() {
            if cue.language == "Chinese" && ms(cue.end) - ms(cue.start) < 720 {
                cue.end = cue.end.max(sec((ms(cue.start) + 720).min(next)));
            }
            next = ms(cue.start);
        }
    }
    Ok(out)
}
/// Spread a segment over its duration by text width when alignment is unusable.
pub fn estimate(r: &Record) -> Vec<Word> {
    let mut units: Vec<String> = Vec::new();
    for part in r.text.split_whitespace() {
        let mut word = String::new();
        for c in part.chars().filter(|c| c.is_alphanumeric() || *c == '\'') {
            if UnicodeWidthStr::width(c.encode_utf8(&mut [0; 4]) as &str) > 1 {
                units.extend((!word.is_empty()).then(|| std::mem::take(&mut word)));
                units.push(c.into());
            } else {
                word.push(c);
            }
        }
        units.extend((!word.is_empty()).then_some(word));
    }
    let width = |s: &str| UnicodeWidthStr::width(s).max(1) as f64;
    let scale = (r.end - r.start) / units.iter().map(|s| width(s)).sum::<f64>().max(1.);
    let mut at = 0.;
    units
        .into_iter()
        .map(|text| {
            let start_time = at;
            at += width(&text) * scale;
            Word {
                text,
                start_time,
                end_time: at,
            }
        })
        .collect()
}
pub fn preserve(old: &[Cue], mut new: Vec<Cue>) -> Result<Vec<Cue>> {
    let canonical = |v: &[Cue]| {
        v.iter()
            .flat_map(|c| c.text.chars())
            .filter(|c| !c.is_whitespace())
            .collect::<String>()
    };
    ensure!(
        canonical(old) == canonical(&new),
        "原文已修改，不能直接用对齐缓存覆盖。请先另存副本。"
    );
    let mut offset = 0;
    let map: HashMap<_, _> = old
        .iter()
        .map(|c| {
            let start = offset;
            offset += c.text.chars().filter(|c| !c.is_whitespace()).count();
            ((start, offset), c)
        })
        .collect();
    offset = 0;
    for x in &mut new {
        let start = offset;
        offset += x.text.chars().filter(|c| !c.is_whitespace()).count();
        if let Some(y) = map.get(&(start, offset)) {
            if y.language == x.language {
                *x = (*y).clone();
            }
        }
    }
    validate(&new).context("重新分段会覆盖手动调整的时间，请先在副本中调整时间轴")?;
    Ok(new)
}
pub fn clipped(c: &[Cue], start: f64, end: f64) -> Vec<Cue> {
    c.iter()
        .filter(|x| ms(x.end) > ms(start) && ms(x.start) < ms(end))
        .cloned()
        .map(|mut x| {
            x.start = sec(ms(x.start.max(start)) - ms(start));
            x.end = sec(ms(x.end.min(end)) - ms(start));
            x
        })
        .collect()
}
pub fn replacements(
    c: &[Cue],
    rows: &[usize],
    pattern: &str,
    to: &str,
    regex: bool,
    translation: bool,
) -> Result<Vec<Cue>> {
    ensure!(!pattern.is_empty(), "请输入查找内容");
    let re = if regex {
        Some(Regex::new(pattern)?)
    } else {
        None
    };
    let mut result = c.to_vec();
    for &i in rows {
        let x = &mut result[i];
        let s = if translation { &x.translation } else { &x.text };
        let value = match &re {
            Some(r) => r.replace_all(s, to).into_owned(),
            None => s.replace(pattern, to),
        };
        if *s != value {
            if translation {
                x.translation = value;
                x.translation_error.clear();
                x.reviewed = false;
            } else {
                x.set_source(value);
            }
        }
    }
    validate(&result)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn chinese_state(parts: &[(&str, f64, f64)]) -> State {
        let mut state = State::default();
        for &(text, start, end) in parts {
            let record = Record {
                start,
                end,
                text: text.into(),
                language: "Chinese".into(),
            };
            state.alignments.push(Some(estimate(&record)));
            state.records.push(Some(record));
            state.duration = end;
        }
        state
    }

    fn lines(cues: &[Cue]) -> Vec<&str> {
        cues.iter().map(|c| c.text.as_str()).collect()
    }

    #[test]
    fn chinese_follows_spoken_clauses_instead_of_waiting_for_the_full_stop() -> Result<()> {
        let s = chinese_state(&[
            ("嗯，我们冷静一下，", 0., 2.32),
            ("慢慢来，", 2.48, 3.20),
            ("先多看点其他的管人。", 3.28, 5.12),
            ("你", 5.28, 5.44),
            ("先摆清楚，先搞清楚一个事情啊。", 6.56, 9.12),
        ]);
        let cues = segment(&s, &Value::Null)?;
        assert_eq!(
            lines(&cues),
            [
                "嗯，我们冷静一下，",
                "慢慢来，",
                "先多看点其他的管人。",
                "你先摆清楚，",
                "先搞清楚一个事情啊。"
            ]
        );
        assert_eq!(ms(cues[3].start), 5280);
        Ok(())
    }

    #[test]
    fn chinese_keeps_restarts_and_moves_the_connector_with_its_clause() -> Result<()> {
        let s = chinese_state(&[
            ("有没有那种，", 0., 0.64),
            ("有没有那种，就是。", 1.12, 1.84),
            ("人还能随着年龄的增长然后脑子慢慢变变变笨掉吗？", 2., 6.6),
            ("感觉，感觉，感觉不是很灵活。", 7., 9.6),
        ]);
        assert_eq!(
            lines(&segment(&s, &Value::Null)?),
            [
                "有没有那种，有没有那种，就是。",
                "人还能随着年龄的增长",
                "然后脑子慢慢变变变笨掉吗？",
                "感觉，感觉，感觉不是很灵活。",
            ]
        );
        Ok(())
    }

    #[test]
    fn chinese_respects_words_numbers_quotes_and_original_text() -> Result<()> {
        let source = "今天的讲座主题是自然语言处理和计算机科学的应用，接下来我们将展示Qwen3-ASR在2026年取得的进展。";
        let s = chinese_state(&[(source, 0., 9.)]);
        let cues = segment(&s, &Value::Null)?;
        assert_eq!(lines(&cues).concat(), source);
        assert!(cues.len() >= 3);
        for word in ["自然语言", "计算机科学", "Qwen3-ASR", "2026年"] {
            assert!(
                cues.iter().any(|c| c.text.contains(word)),
                "{word} in {:?}",
                lines(&cues)
            );
        }
        let s = chinese_state(&[("我们提前告诉过大家：“请带上自己的学生证。”", 0., 4.)]);
        assert_eq!(
            lines(&segment(&s, &Value::Null)?),
            ["我们提前告诉过大家：", "“请带上自己的学生证。”"]
        );
        Ok(())
    }

    #[test]
    fn chinese_short_reaction_uses_only_the_available_silence() -> Result<()> {
        let mut s = chinese_state(&[
            ("嗯。", 0., 0.16),
            ("好。", 0.5, 0.7),
            ("明白了。", 3., 3.2),
        ]);
        s.duration = 3.4;
        let cues = segment(&s, &Value::Null)?;
        assert_eq!(
            cues.iter().map(|c| ms(c.end)).collect::<Vec<_>>(),
            [500, 1220, 3400]
        );
        let fixed = serde_json::json!({"segmentation_mode":"fixed","max_chars":30});
        let cues = segment(&s, &fixed)?;
        assert_eq!(
            cues.iter().map(|c| ms(c.end)).collect::<Vec<_>>(),
            [160, 700, 3200]
        );
        Ok(())
    }

    #[test]
    fn chinese_merges_unfinished_modifiers_only_across_short_gaps() -> Result<()> {
        for (pause, count) in [(1., 1), (2.5, 2)] {
            let s = chinese_state(&[
                ("其实大家都会很。", 0., 1.2),
                ("紧张。", 1.2 + pause, 1.7 + pause),
            ]);
            let cues = segment(&s, &Value::Null)?;
            assert_eq!(cues.len(), count);
            assert_eq!(lines(&cues).concat(), "其实大家都会很。紧张。");
        }
        Ok(())
    }

    fn state(text: &str, language: &str, words: Vec<Word>) -> State {
        State {
            records: vec![Some(Record {
                start: 2.,
                end: 6.,
                text: text.into(),
                language: language.into(),
            })],
            alignments: vec![Some(words)],
            ..Default::default()
        }
    }
    #[test]
    fn symbols_do_not_break_segments() -> Result<()> {
        let options = serde_json::json!({});
        for (language, text, kept) in [
            ("Chinese", "今天气温25℃。", "今天气温25"),
            ("Chinese", "这套房子一百二十㎡。", "这套房子一百二十"),
            ("English", "It runs on GeForce™.", "It runs on GeForce"),
        ] {
            // Units as produced by the worker, which drops symbols.
            let words = estimate(&Record {
                start: 2.,
                end: 6.,
                text: kept.into(),
                language: language.into(),
            });
            let cues = segment(&state(text, language, words), &options)?;
            assert_eq!(
                cues.iter().map(|c| c.text.as_str()).collect::<String>(),
                text
            );
        }
        // Symbols alone are skipped instead of failing the whole project.
        let mut s = state("你好", "Chinese", vec![]);
        s.alignments[0] = Some(estimate(s.records[0].as_ref().unwrap()));
        for text in ["。", "♪～", "..."] {
            s.records.push(Some(Record {
                start: 7.,
                end: 8.,
                text: text.into(),
                language: "Chinese".into(),
            }));
            s.alignments.push(None);
        }
        assert_eq!(segment(&s, &options)?.len(), 1);
        Ok(())
    }
    #[test]
    fn estimated_times_cover_the_segment_and_are_marked() -> Result<()> {
        let text = "We met 小明 at 3:30, 對吧？";
        let mut s = state(text, "Chinese", vec![]);
        let words = estimate(s.records[0].as_ref().unwrap());
        assert_eq!(words[0].start_time, 0.);
        assert!((words.last().unwrap().end_time - 4.).abs() < 1e-9);
        s.alignments[0] = Some(words);
        assert!(!segment(&s, &Value::Null)?[0].estimated);
        s.estimated = vec![0];
        let cues = segment(&s, &Value::Null)?;
        assert!(cues.iter().all(|c| c.estimated));
        assert!(cues[0].issues(None).contains(&"时间待核对"));
        Ok(())
    }
}
