use anyhow::{ensure, Result};
use hound::WavReader;
use serde_json::Value;
use std::{fs::File, io::BufReader};

pub const RATE: usize = 16000;
pub struct Audio(WavReader<BufReader<File>>);
impl Audio {
    pub fn open(req: &Value) -> Result<Self> {
        let input = WavReader::open(req["wav"].as_str().unwrap_or_default())?;
        let spec = input.spec();
        ensure!(
            spec.sample_rate == RATE as u32 && spec.channels == 1 && spec.bits_per_sample == 16,
            "推理需要单声道 16 kHz PCM16 音频"
        );
        Ok(Self(input))
    }

    pub fn read(&mut self, a: f64, b: f64, out: &mut Vec<f32>) -> Result<usize> {
        let sample = |time: f64| (time * RATE as f64).round_ties_even() as u32;
        let start = sample(a);
        let end = sample(b).min(self.0.duration());
        ensure!(end > start, "推理片段超出音频范围");
        self.0.seek(start)?;
        let n = (end - start) as usize;
        out.reserve(n);
        for s in self.0.samples::<i16>().take(n) {
            out.push(s? as f32 / 32768.);
        }
        Ok(n)
    }
}

// Silero thresholds and durations are specified in samples. The pipeline
// adds each 5-minute block's absolute start after receiving these offsets.
pub fn speech(prob: &[f64], samples: usize) -> Vec<[f64; 2]> {
    const PAD: usize = 2880;
    const HOP: usize = 512;
    const LIMIT: usize = RATE * 24 - HOP - 2 * PAD;
    let mut spans = Vec::new();
    let (mut start, mut quiet) = (None, None);
    let mut longest = (0, 0);
    for (i, &p) in prob.iter().enumerate() {
        let t = i * HOP;
        if p >= 0.35 {
            if let Some(q) = quiet.take() {
                let gap = t - q;
                if gap > 1568 && gap > longest.1 {
                    longest = (q, gap);
                }
            }
            if start.is_none() {
                start = Some(t);
                continue;
            }
        }
        let Some(mut a) = start else { continue };
        if t - a > LIMIT {
            if longest.1 == 0 {
                spans.push([a, t]);
                start = None;
                quiet = None;
                continue;
            }
            spans.push([a, longest.0]);
            a = longest.0 + longest.1;
            start = Some(a);
            quiet = None;
            longest = (0, 0);
        }
        if p < 0.2 {
            let q = *quiet.get_or_insert(t);
            if t - q >= 5600 {
                if q - a > 2880 {
                    spans.push([a, q]);
                }
                start = None;
                quiet = None;
                longest = (0, 0);
            }
        }
    }
    if let Some(a) = start {
        if samples.saturating_sub(a) > 2880 {
            spans.push([a, samples]);
        }
    }
    let n = spans.len();
    for i in 0..n {
        if i == 0 {
            spans[i][0] = spans[i][0].saturating_sub(PAD);
        }
        if i + 1 < n {
            let pad = PAD.min((spans[i + 1][0] - spans[i][1]) / 2);
            spans[i][1] += pad;
            spans[i + 1][0] -= pad;
        } else {
            spans[i][1] = (spans[i][1] + PAD).min(samples);
        }
    }
    spans
        .into_iter()
        .map(|x| x.map(|t| t as f64 / RATE as f64))
        .collect()
}

fn dist(a: &[f32], b: &[f32]) -> f64 {
    a.iter().zip(b).map(|(x, y)| f64::from(x - y).powi(2)).sum()
}

// Ward linkage via reciprocal nearest neighbours. Sort merges by height
// before cutting the tree. For long recordings, bound memory with k-means.
pub fn groups(x: &[Vec<f32>], count: usize) -> Vec<usize> {
    let n = x.len();
    if count < 2 || n < 2 {
        return vec![0; n];
    }
    let count = count.min(n);
    if n > 2500 {
        return partition(x, count);
    }
    let mut d = vec![0.; n * n];
    for i in 0..n {
        for j in 0..i {
            d[i * n + j] = dist(&x[i], &x[j]);
            d[j * n + i] = d[i * n + j];
        }
    }
    let mut size = vec![1.; n];
    let mut chain = Vec::<usize>::new();
    let mut merges = Vec::new();
    while merges.len() + 1 < n {
        if chain.is_empty() {
            chain.push(size.iter().position(|&w| w > 0.).unwrap());
        }
        let a = *chain.last().unwrap();
        let last = chain.iter().rev().nth(1).copied();
        let mut b = last.unwrap_or(a);
        let mut best = if a == b { f64::INFINITY } else { d[a * n + b] };
        for j in 0..n {
            if j != a && size[j] > 0. && d[a * n + j] < best {
                b = j;
                best = d[a * n + j];
            }
        }
        if Some(b) != last {
            chain.push(b);
            continue;
        }
        chain.truncate(chain.len() - 2);
        merges.push((best, a, b));
        for j in 0..n {
            if j != a && j != b && size[j] > 0. {
                let s = size[j];
                let updated = ((s + size[a]) * d[a * n + j] + (s + size[b]) * d[b * n + j]
                    - s * best)
                    / (s + size[a] + size[b]);
                d[a * n + j] = updated;
                d[j * n + a] = updated;
            }
        }
        size[a] += size[b];
        size[b] = 0.;
    }
    merges.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut labels: Vec<_> = (0..n).collect();
    for &(_, a, b) in merges.iter().take(n - count) {
        let (keep, drop) = (labels[a], labels[b]);
        for label in &mut labels {
            if *label == drop {
                *label = keep;
            }
        }
    }
    let mut assigned = std::collections::HashMap::new();
    for l in &mut labels {
        let id = assigned.len();
        *l = *assigned.entry(*l).or_insert(id);
    }
    labels
}

fn partition(x: &[Vec<f32>], count: usize) -> Vec<usize> {
    let mut centers: Vec<_> = (0..count).map(|i| x[i * x.len() / count].clone()).collect();
    let mut labels = vec![usize::MAX; x.len()];
    for _ in 0..24 {
        let mut sums = vec![vec![0.; x[0].len()]; count];
        let mut sizes = vec![0; count];
        let mut changed = false;
        for (v, l) in x.iter().zip(&mut labels) {
            let j = centers
                .iter()
                .enumerate()
                .map(|(i, c)| (i, dist(c, v)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .unwrap()
                .0;
            changed |= *l != j;
            *l = j;
            sizes[j] += 1;
            for (s, t) in sums[j].iter_mut().zip(v) {
                *s += *t;
            }
        }
        if !changed {
            break;
        }
        for ((c, sum), n) in centers.iter_mut().zip(sums).zip(sizes) {
            if n > 0 {
                *c = sum.into_iter().map(|s| s / n as f32).collect();
            }
        }
    }
    labels
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn vad_limits_and_padding() {
        assert!(speech(&[0.; 100], 51200).is_empty());
        assert!(speech(&[1.; 5], 2560).is_empty());
        let mut p = vec![1.; 800];
        p[100..107].fill(0.);
        let s = speech(&p, p.len() * 512);
        assert_eq!(s.len(), 2);
        assert_eq!(s[0][1], s[1][0]);
        assert_eq!(s[1][1], 25.6);
    }
    #[test]
    fn ward_finds_two_speakers() {
        let x = [vec![1., 0.], vec![0., 1.], vec![0.9, 0.], vec![0., 0.8]];
        assert_eq!(groups(&x, 2), [0, 1, 0, 1]);
        assert_eq!(groups(&x, 1), [0; 4]);
    }
}
