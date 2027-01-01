use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{fmt::Write, sync::LazyLock};
use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Beat {
    pub offset: usize,
    pub fraction: f64,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Caption {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beats: Vec<Beat>,
}
static HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"^(?:([0-9]{1,6}):)?([0-5][0-9]):([0-5][0-9])[,.]([0-9]{3})[ \t]+-->[ \t]+(?:([0-9]{1,6}):)?([0-5][0-9]):([0-5][0-9])[,.]([0-9]{3})"
).unwrap()
});
pub fn parse(input: &str, duration: f64) -> Vec<Caption> {
    let s = input
        .trim_start_matches('\u{feff}')
        .replace("\r\n", "\n")
        .replace(['\r', '\u{c}', '\u{85}', '\u{2028}', '\u{2029}'], "\n");
    let mut lines = s.trim().lines().peekable();
    let mut out = vec![];
    while let Some(line) = lines.next() {
        let Some(m) = HEADER.captures(line) else {
            continue;
        };
        let n = |i| {
            m.get(i)
                .and_then(|v| v.as_str().parse::<f64>().ok())
                .unwrap_or(0.)
        };
        let stamp = |i| n(i) * 3600. + n(i + 1) * 60. + n(i + 2) + n(i + 3) / 1000.;
        let start = stamp(1);
        let end = duration.min(stamp(5));
        let mut text = String::new();
        while let Some(next) = lines.next_if(|v| !v.trim_matches([' ', '\t']).is_empty()) {
            if !text.is_empty() {
                text.push('\n')
            }
            text.push_str(next)
        }
        if start < end && !text.trim().is_empty() {
            out.push(Caption {
                start,
                end,
                text: text.trim().into(),
                beats: vec![],
            });
        }
    }
    out.sort_by(|a, b| a.start.total_cmp(&b.start));
    out
}
pub fn format(cues: &[Caption], vtt: bool) -> String {
    let mut text = if vtt {
        "WEBVTT\n\n".to_owned()
    } else {
        String::new()
    };
    let stamp = |s: f64| {
        let ms = (s * 1000.).round_ties_even() as u64;
        format!(
            "{:02}:{:02}:{:02}{}{:03}",
            ms / 3600000,
            ms / 60000 % 60,
            ms / 1000 % 60,
            if vtt { '.' } else { ',' },
            ms % 1000
        )
    };
    let mut order = cues.iter().collect::<Vec<_>>();
    order.sort_by(|a, b| a.start.total_cmp(&b.start));
    for (i, c) in order.into_iter().enumerate() {
        if !vtt {
            writeln!(text, "{}", i + 1).unwrap()
        }
        writeln!(
            text,
            "{} --> {}\n{}\n",
            stamp(c.start),
            stamp(c.end),
            c.text.trim()
        )
        .unwrap();
    }
    text
}

fn align(text: &str, tokens: &[(String, f64)]) -> Option<Vec<(usize, f64)>> {
    let mut cursor = 0;
    let mut gap = 0;
    let mut anchors = vec![];
    let mut utf16 = 0;
    for (word, time) in tokens {
        let word = word.trim();
        if word.is_empty() || (word.starts_with("[_") && word.ends_with(']')) {
            continue;
        }
        if word.contains('\u{fffd}') {
            gap += word.encode_utf16().count();
            continue;
        }
        let rest = text[cursor..].trim_start();
        let skip = rest.find(word)?;
        if rest[..skip].encode_utf16().count() > gap {
            return None;
        }
        let begin = text.len() - rest.len() + skip;
        let offset = utf16 + text[cursor..begin].encode_utf16().count();
        cursor = begin + word.len();
        utf16 = offset + word.encode_utf16().count();
        gap = 0;
        let first = word.chars().next()?;
        if !first.is_alphanumeric() {
            continue;
        }
        if first < '\u{3000}'
            && text[..begin]
                .chars()
                .next_back()
                .is_some_and(|c| c < '\u{3000}' && c.is_alphanumeric())
        {
            continue;
        }
        anchors.push((offset, *time))
    }
    (text[cursor..].encode_utf16().count() <= gap).then_some(anchors)
}
/// Text ranges use graphemes, while persisted word positions use UTF-16 offsets.
pub fn segment(input: &str, start: f64, end: f64, tokens: &[(String, f64)]) -> Vec<Caption> {
    let text = input.trim();
    let mut points = text
        .grapheme_indices(true)
        .map(|(i, _)| i)
        .collect::<Vec<_>>();
    let len = points.len();
    points.push(text.len());
    let limit = if text.chars().any(|c| c >= '\u{3000}') {
        20
    } else {
        48
    };
    let mut anchors = align(text, tokens)
        .unwrap_or_default()
        .into_iter()
        .peekable();
    let mut i = 0;
    let mut utf16 = 0;
    let mut out = vec![];
    while i < len {
        let mut j = (i + limit).min(len);
        if j < len {
            for k in ((i + limit / 2 + 1)..=j).rev() {
                if "，、。？！,.!? ".contains(text[points[k - 1]..].chars().next().unwrap()) {
                    j = k;
                    break;
                }
            }
        }
        let raw = &text[points[i]..points[j]];
        let value = raw.trim();
        if !value.is_empty() && end > start {
            let a = start + (end - start) * i as f64 / len as f64;
            let b = start + (end - start) * j as f64 / len as f64;
            let offset = utf16
                + raw[..raw.len() - raw.trim_start().len()]
                    .encode_utf16()
                    .count();
            let stop = offset + value.encode_utf16().count();
            let mut beats = Vec::<Beat>::new();
            while let Some((pos, time)) = anchors.next_if(|(pos, _)| *pos < stop) {
                if pos < offset || !(a <= time && time < b) {
                    continue;
                }
                let fraction = (time - a) / (b - a);
                if beats.last().is_none_or(|x| fraction > x.fraction) {
                    beats.push(Beat {
                        offset: pos - offset,
                        fraction,
                    });
                }
            }
            if beats.len() < 2 {
                beats.clear()
            }
            out.push(Caption {
                start: a,
                end: b,
                text: value.to_string(),
                beats,
            });
        }
        i = j;
        utf16 += raw.encode_utf16().count();
    }
    out
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn oracle() {
        let file = std::path::PathBuf::from(std::env::var_os("MIO_ORACLE_DIR").unwrap())
            .join("captions.json");
        let data: serde_json::Value =
            serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        for check in data["formats"].as_array().unwrap() {
            let cues = parse(
                check["input"].as_str().unwrap(),
                check["duration"].as_f64().unwrap(),
            );
            assert_eq!(format(&cues, true), check["vtt"].as_str().unwrap());
            assert_eq!(format(&cues, false), check["srt"].as_str().unwrap());
            assert_eq!(
                cues,
                serde_json::from_value::<Vec<Caption>>(check["cues"].clone()).unwrap()
            )
        }
        for check in data["segments"].as_array().unwrap() {
            let tokens = check["tokens"]
                .as_array()
                .unwrap()
                .iter()
                .map(|v| {
                    (
                        v["word"].as_str().unwrap().to_owned(),
                        v["t"].as_f64().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            let result = segment(check["input"].as_str().unwrap(), 0., 5., &tokens);
            assert_eq!(
                result,
                serde_json::from_value::<Vec<Caption>>(check["expected"].clone()).unwrap()
            )
        }
    }
}
