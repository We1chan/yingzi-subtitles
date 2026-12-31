//! Score Chinese subtitle boundaries without changing the aligner's character units.
use super::{ending, spoken};
use jieba_rs::{Jieba, Tag};
use std::sync::LazyLock;
use unicode_width::UnicodeWidthStr;

static DICTIONARY: LazyLock<Jieba> = LazyLock::new(Jieba::new);

// The recognizer sometimes inserts a full stop at a VAD boundary in the
// middle of a modifier or introduction. Leave the transcript itself intact.
pub(super) fn unfinished(left: &str) -> bool {
    left.strip_suffix('。').is_some_and(|s| {
        s.ends_with(['很', '把', '被', '让', '叫'])
            || ["比如", "我说", "叫做", "显得", "因为", "所以"]
                .iter()
                .any(|w| s.ends_with(w))
    })
}

// A restart often has a sizeable pause in the middle ("我上次…我上次").
fn repeats(left: &str, right: &str) -> bool {
    right
        .char_indices()
        .skip(1)
        .take(5)
        .take_while(|(_, c)| c.is_alphanumeric())
        .any(|(i, c)| left.ends_with(&right[..i + c.len_utf8()]))
}

fn starts_clause(right: &str) -> bool {
    [
        "但是",
        "不过",
        "然后",
        "所以",
        "因此",
        "而且",
        "另外",
        "如果",
        "因为",
        "虽然",
        "尽管",
        "否则",
        "接下来",
        "与此同时",
        "也就是说",
        "而不是",
        "反而",
        "其实",
        "不管",
        "可是",
    ]
    .iter()
    .any(|s| right.starts_with(s))
}

fn boundary(left: &str, right: &str, gap: f64, tag: &Tag<'_>, next: &Tag<'_>) -> f64 {
    let comma = left.ends_with(['，', ',', '；', ';', '：', ':']);
    let starter = starts_clause(right);
    let before = left.trim_end_matches(['，', ',']);
    let particle = before.ends_with(['吗', '呢', '吧', '啊', '呀', '嘛', '啦']);
    let mut cost = if comma {
        0.
    } else if starter || particle {
        1.5
    } else if gap >= 0.6 {
        2.
    } else if gap >= 0.3 {
        8.
    } else {
        12.
    };
    // Keep prepositions, conjunctions and adverbs with their complements,
    // and structural/final particles with the phrase that precedes them.
    let dependent = matches!(tag.tag, "p" | "c" | "d" | "uj" | "ud" | "uv")
        || matches!(
            tag.word,
            "我" | "你" | "他" | "她" | "很" | "最" | "让" | "是" | "要" | "想"
        )
        || left.ends_with('、')
        || unfinished(left);
    let suffix = matches!(
        next.word,
        "了" | "着" | "的" | "地" | "得" | "吗" | "呢" | "吧" | "嘛" | "啊" | "呀"
    );
    if !comma && dependent || suffix {
        cost += 12.;
    }
    if starter
        || particle
        || (comma
            && (right.starts_with('先') || matches!(next.word, "大家" | "我们" | "你们" | "他们")))
    {
        cost -= 1.5;
    }
    // Fillers and clause introductions belong with the following speech.
    if matches!(tag.word, "嗯" | "呃" | "哦")
        || starts_clause(tag.word)
        || before.ends_with("然后呢")
        || before.ends_with("所以呢")
        || (gap < 0.9 && (tag.word == next.word || repeats(before, right)))
        || (comma
            && gap < 0.2
            && (matches!(tag.word, "之后" | "之前" | "以后" | "以前") || next.word == "也"))
    {
        cost += 8.;
    }
    cost - 4. * gap.clamp(0., 1.)
}

fn line_cost(width: f64, seconds: f64) -> f64 {
    // Prefer a short spoken clause. Let complete phrases run longer when the
    // alternative would be an abrupt cut or a flash of one or two characters.
    1.5 + 0.07 * (width - 9.).max(0.).powi(2)
        + 2. * (seconds - 1.9).clamp(0., 2.).powi(2)
        + 1.2 * (4. - width).max(0.).powi(2)
        + 20. * (0.8 - seconds).max(0.).powi(2)
}

pub(super) fn breaks(text: &str, words: &[(usize, f64, f64)], blocked: &[bool]) -> Vec<usize> {
    let mut tags = DICTIONARY.tag(text, true);
    tags.retain(|t| spoken(t.word));
    let n = words.len();
    let mut widths = vec![0.; n + 1];
    let mut costs = vec![0.; n + 1];
    let mut prev = vec![0; n + 1];
    let mut starts = vec![0];
    let mut offset = 0;
    let mut j = 0;
    for (i, &(end, _, time)) in words.iter().enumerate() {
        let b = i + 1;
        let part = text[offset..end].trim();
        widths[b] =
            widths[i]
                + UnicodeWidthStr::width(part.trim_end_matches([
                    '，', ',', '。', '！', '？', '!', '?', '；', ';', '：', ':',
                ])) as f64
                    / 2.;
        offset = end;
        let left = text[..end].trim_end();
        let gap = words.get(b).map_or(0., |w| w.1 - time);
        // Use UTF-8 offsets, since one timestamp can cover several characters
        // and punctuation is absent from the alignment.
        while tags.get(j).is_some_and(|t| t.byte_end <= end) {
            j += 1;
        }
        if gap < 2. && b < n && (blocked[b] || tags.get(j).is_some_and(|t| t.byte_start < end)) {
            continue;
        }
        let sentence = ending(left, false) && !unfinished(left);
        let hard = b == n
            || gap >= 2.
            || (sentence && gap >= 0.5)
            || (gap >= 1.4 && left.ends_with(['，', ',', '；', ';']));
        let penalty = if hard {
            0.
        } else if sentence {
            // Strong preference, but "好。嗯。" need not flash twice in half a second.
            -5. - 4. * gap.max(0.)
        } else {
            match (tags[..j].last(), tags.get(j)) {
                (Some(tag), Some(next)) => boundary(left, text[end..].trim_start(), gap, tag, next),
                _ => continue,
            }
        };
        // Shortest path through word boundaries since the last sentence end.
        // Always permit one indivisible unit, even a very long model number.
        costs[b] = f64::INFINITY;
        for (k, &a) in starts.iter().rev().enumerate() {
            let width = widths[b] - widths[a];
            let seconds = time - words[a].1;
            if k > 0 && (width > 22. || seconds > 5.) {
                break;
            }
            let cost = costs[a] + line_cost(width, seconds) + penalty;
            if cost < costs[b] {
                costs[b] = cost;
                prev[b] = a;
            }
        }
        if hard {
            starts.clear();
        }
        starts.push(b);
    }
    let mut result = Vec::new();
    let mut b = n;
    while b > 0 {
        result.push(b);
        b = prev[b];
    }
    result.reverse();
    result
}
