//! Shared GUI and MCP search. Offsets refer to the original UTF-16 text
//! because PDFium exports one character rectangle per UTF-16 code unit.
use super::MAX_HITS;
use serde_json::{Value, json};
use unicode_normalization::{
    UnicodeNormalization,
    char::{compose, is_combining_mark},
};

// ECMAScript \s used by the WebView text cache.
fn space(c: char) -> bool {
    c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace())
}

pub(super) fn fold(s: &str) -> String {
    let mut text = s.nfkc().collect::<String>().to_lowercase();
    text.retain(|c| !space(c));
    text
}

fn joins_hangul(unit: &str, c: char) -> bool {
    if !matches!(c, '\u{1161}'..='\u{1175}' | '\u{11a8}'..='\u{11c2}'
        | '\u{3130}'..='\u{318f}' | '\u{ffa0}'..='\u{ffdc}')
    {
        return false;
    }
    let Some(next) = std::iter::once(c).nfkc().next() else {
        return false;
    };
    matches!(next, '\u{1161}'..='\u{1175}' | '\u{11a8}'..='\u{11c2}')
        && unit
            .nfkc()
            .last()
            .and_then(|prev| compose(prev, next))
            .is_some()
}

// Only visit the source once, even for repeated matches. Keep an entire
// normalization unit together when kana contract or ligatures expand.
fn source_ranges(text: &str, matches: &mut [(usize, usize)]) -> usize {
    let mut chars = text.char_indices().peekable();
    let (mut original, mut folded, mut at, mut start) = (0, 0, 0, 0);
    while let Some((i, first)) = chars.next() {
        let mut end = i + first.len_utf8();
        while let Some(&(_, next)) = chars.peek() {
            if !is_combining_mark(next)
                && !matches!(next, 'ﾞ' | 'ﾟ')
                && !joins_hangul(&text[i..end], next)
            {
                break;
            }
            end += next.len_utf8();
            chars.next();
        }
        let unit = &text[i..end];
        let len = if unit.len() == 1 {
            usize::from(!space(first))
        } else {
            unit.nfkc()
                .flat_map(char::to_lowercase)
                .filter(|c| !space(*c))
                .map(char::len_utf8)
                .sum()
        };
        let next = folded + len;
        let until = original + unit.encode_utf16().count();
        while at < matches.len() && matches[at].0 < next {
            if matches[at].0 >= folded {
                start = original;
            }
            if matches[at].1 > next {
                break;
            }
            matches[at] = (start, until);
            at += 1;
        }
        if at == matches.len() {
            break;
        }
        folded = next;
        original = until;
    }
    at
}

fn collapsed(units: &[u16]) -> String {
    let mut out = String::new();
    for c in char::decode_utf16(units.iter().copied()) {
        let c = c.unwrap_or(char::REPLACEMENT_CHARACTER);
        if !space(c) {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    out
}

fn hit(units: &[u16], page: usize, start: usize, end: usize) -> Value {
    let mut from = start.saturating_sub(11);
    let mut to = (end + 15).min(units.len());
    // Do not split a supplementary character at either excerpt boundary.
    if from > 0 && (0xdc00..=0xdfff).contains(&units[from]) {
        from -= 1;
    }
    if to < units.len() && (0xdc00..=0xdfff).contains(&units[to]) {
        to += 1;
    }
    let mark_start = collapsed(&units[from..start]).encode_utf16().count();
    let mut mark_end = mark_start + collapsed(&units[start..end]).encode_utf16().count();
    let mut display = collapsed(&units[from..to]);
    if display.encode_utf16().count() > 220 {
        let mut used = 0;
        display = display
            .chars()
            .take_while(|c| {
                used += c.len_utf16();
                used <= 219
            })
            .collect();
        // Whole characters were kept, so this never splits a surrogate pair.
        mark_end = mark_end.min(display.encode_utf16().count());
        display.push('…');
    }
    json!({"page":page,"ocr":false,"start":start,"end":end,
        "display":display,"markStart":mark_start,"markEnd":mark_end})
}

pub(crate) fn search_hits(text: &str, page: usize, term: &str, limit: usize) -> Vec<Value> {
    let key = fold(term);
    if key.is_empty() || limit == 0 {
        return Vec::new();
    }
    let folded = fold(text);
    let mut matches: Vec<_> = folded
        .match_indices(&key)
        .take(limit.min(MAX_HITS))
        .map(|(start, value)| (start, start + value.len()))
        .collect();
    if matches.is_empty() {
        return Vec::new();
    }
    let n = source_ranges(text, &mut matches);
    let units: Vec<_> = text.encode_utf16().collect();
    matches
        .into_iter()
        .take(n)
        .map(|(start, end)| hit(&units, page, start, end))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_match_mark_is_clipped_to_shown_text() {
        let term = "😀".repeat(150);
        // The prefix shifts the cut to either side of a surrogate pair.
        for (prefix, mark_end) in [("", 218usize), ("a", 219)] {
            let hits = search_hits(&format!("{prefix}{term}"), 0, &term, 10);
            assert_eq!(hits.len(), 1);
            let hit = &hits[0];
            assert_eq!(hit["start"], json!(prefix.len()));
            assert_eq!(hit["end"], json!(prefix.len() + 300));
            assert_eq!(hit["markStart"], json!(prefix.len()));
            assert_eq!(hit["markEnd"], json!(mark_end));

            let display = hit["display"].as_str().unwrap();
            assert!(display.ends_with('…'));
            let shown: Vec<_> = display.encode_utf16().collect();
            let marked = String::from_utf16(&shown[prefix.len()..mark_end]).unwrap();
            assert_eq!(marked, "😀".repeat(109));
        }
    }

    #[test]
    fn match_filling_display_limit_is_not_clipped() {
        let text = "x".repeat(220);
        let hits = search_hits(&text, 0, &text, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["display"], json!(text));
        assert_eq!(hits[0]["markEnd"], json!(220));
        assert_eq!(hits[0]["end"], json!(220));
    }
}
