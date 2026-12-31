//! A PDF comment just before the final startxref leaves all object and xref
//! offsets unchanged. It contains only a page bitset, never recognized text.
//! A checksum over the PDF and bitset invalidates the hint after external
//! edits (including incremental updates). Missing/invalid hints mean run OCR.
use crate::pdf::PageEdit;
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

pub type Completed = BTreeSet<usize>;
const PREFIX: &[u8] = b"%MaimaiOCR1 ";
const XREF: &[u8] = b"startxref";

fn xref(bytes: &[u8]) -> Option<usize> {
    // Locate the final trailer relative to EOF, not the end of padding
    // accepted by PDF readers. Keep all padding in the checksum and output.
    let end = bytes
        .iter()
        .rposition(|b| !matches!(b, 0 | 9 | 10 | 12 | 13 | 32))?
        + 1;
    let tail = end.saturating_sub(1024);
    let i = tail
        + bytes[tail..end]
            .windows(XREF.len())
            .rposition(|s| s == XREF)?;
    // A repaired PDF can have a stale trailer in an earlier revision. Do
    // not insert bytes there and shift objects in the subsequent update.
    let offset = bytes[i + XREF.len()..end]
        .strip_suffix(b"%%EOF")?
        .trim_ascii();
    if offset.is_empty() || !offset.iter().all(u8::is_ascii_digit) {
        return None;
    }
    (i > 0 && matches!(bytes[i - 1], b'\r' | b'\n')).then_some(i)
}

pub fn can_stamp(bytes: &[u8]) -> bool {
    xref(bytes).is_some()
}

fn checksum(head: &[u8], tail: &[u8], mask: &[u8]) -> [u8; 32] {
    Sha256::new()
        .chain_update(head)
        .chain_update(tail)
        .chain_update(mask)
        .finalize()
        .into()
}

fn parse(bytes: &[u8]) -> Option<(usize, Vec<u8>)> {
    let at = xref(bytes)?;
    let line = bytes[..at].strip_suffix(b"\n")?;
    let start = line.len().saturating_sub(2048);
    let pos = start
        + line[start..]
            .iter()
            .rposition(|&b| b == b'\n' || b == b'\r')?
        + 1;
    let entry = line[pos..].strip_prefix(PREFIX)?;
    let data = STANDARD.decode(entry).ok()?;
    if !(33..=32 + 10_000 / 8).contains(&data.len()) {
        return None;
    }
    let (hash, bits) = data.split_at(32);
    if hash != checksum(&bytes[..pos], &bytes[at..], bits) {
        return None;
    }
    Some((pos, bits.to_vec()))
}

// Read before handing ownership of a possibly large inserted PDF to PDFium.
// The actual page count is known only after the import has succeeded.
pub struct Hint(Option<Vec<u8>>);

pub fn read(bytes: &[u8]) -> Hint {
    Hint(parse(bytes).map(|(_, bits)| bits))
}

impl Hint {
    pub fn pages(self, count: usize) -> Completed {
        let Some(bits) = self.0.filter(|v| v.len() == count.div_ceil(8)) else {
            return Completed::new();
        };
        (0..count)
            .filter(|i| bits[i / 8] & (1 << (i % 8)) != 0)
            .map(|i| i + 1)
            .collect()
    }
}

/// Only used for unprotected documents. PDFium drops comments when rewriting;
/// when just updating the completion hint, replace our previous comment.
pub fn stamp(mut bytes: Vec<u8>, count: usize, pages: &Completed) -> Result<Vec<u8>> {
    if pages.is_empty() {
        return Ok(bytes);
    }
    let at = xref(&bytes).ok_or_else(|| anyhow::anyhow!("PDF の末尾を確認できません。"))?;
    let pos = parse(&bytes).map_or(at, |(pos, _)| pos);
    let mut bits = vec![0u8; count.div_ceil(8)];
    for &page in pages {
        ensure!((1..=count).contains(&page), "OCR のページ番号が不正です。");
        bits[(page - 1) / 8] |= 1 << ((page - 1) % 8);
    }
    let mut payload = checksum(&bytes[..pos], &bytes[at..], &bits).to_vec();
    payload.extend_from_slice(&bits);
    let mut entry = PREFIX.to_vec();
    entry.extend_from_slice(STANDARD.encode(payload).as_bytes());
    entry.push(b'\n');
    bytes.splice(pos..at, entry);
    Ok(bytes)
}

/// For each output page, identify the unchanged input page, if any.
/// Page selection and insertion indices have already been validated by PDFium's wrapper.
pub fn page_map(count: usize, cmd: &PageEdit, new_count: usize) -> Result<Vec<Option<usize>>> {
    let mut pages: Vec<_> = (1..=count).map(Some).collect();
    let selected: Completed = cmd.pages.iter().copied().collect();
    match cmd.action.as_str() {
        "extract" => pages = cmd.pages.iter().copied().map(Some).collect(),
        "delete" | "move" => {
            pages.retain(|p| !selected.contains(&p.unwrap()));
            if cmd.action == "move" {
                pages.splice(cmd.at - 1..cmd.at - 1, cmd.pages.iter().copied().map(Some));
            }
        }
        "insert" | "appendImage" | "blank" => {
            ensure!(new_count > count, "挿入ページ数を確認できません。");
            pages.splice(cmd.at..cmd.at, std::iter::repeat_n(None, new_count - count));
        }
        "split" => {
            for n in selected.into_iter().rev() {
                pages.splice(n - 1..n, [None, None]);
            }
        }
        "crop" | "rotate" => {
            for n in selected {
                pages[n - 1] = None;
            }
        }
        _ => anyhow::bail!("ページ操作を確認してください。"),
    }
    ensure!(pages.len() == new_count, "ページ数が一致しません。");
    Ok(pages)
}

pub fn remap(saved: &Completed, map: &[Option<usize>]) -> Completed {
    map.iter()
        .enumerate()
        .filter_map(|(i, p)| p.is_some_and(|n| saved.contains(&n)).then_some(i + 1))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_marker_is_replaced_and_invalidated_on_change() -> Result<()> {
        let raw = b"%PDF-1.7\ntrailer\n<<>>\r\nstartxref\r\n111\r\n%%EOF\r\n".to_vec();
        let pages = Completed::from([1, 8, 9, 9999, 10000]);
        let first = stamp(raw.clone(), 10000, &pages)?;
        assert_eq!(read(&first).pages(10000), pages);
        let updated = stamp(first.clone(), 10000, &Completed::from([3]))?;
        assert_eq!(updated.len(), first.len());
        assert_eq!(read(&updated).pages(10000), Completed::from([3]));
        for i in [6, 40, first.len() - 2] {
            let mut bad = first.clone();
            bad[i] ^= 1;
            assert!(read(&bad).pages(10000).is_empty());
        }
        assert!(
            read(&[first.as_slice(), b"\nstartxref\n212\n%%EOF"].concat())
                .pages(10000)
                .is_empty()
        );
        assert_eq!(stamp(raw.clone(), 2, &Completed::new())?, raw);
        assert!(stamp(raw, 2, &Completed::from([3])).is_err());
        Ok(())
    }

    #[test]
    fn trailing_pdf_whitespace_is_preserved_and_checked() -> Result<()> {
        let mut raw = b"%PDF-1.7\ntrailer\n<<>>\nstartxref\n111\n%%EOF\n".to_vec();
        raw.extend([b' '; 192]);
        raw.extend([0, 9, 10, 12, 13, 32].repeat(4096));
        let pages = Completed::from([1, 2]);
        let mut saved = stamp(raw.clone(), 2, &pages)?;
        assert!(saved.ends_with(&raw[xref(&raw).unwrap()..]));
        assert_eq!(read(&saved).pages(2), pages);
        assert_eq!(stamp(saved.clone(), 2, &pages)?, saved);
        saved.pop();
        assert!(read(&saved).pages(2).is_empty());
        assert!(!can_stamp(b"%PDF-1.7\ntrailer\n<<>>\n%%EOF\n"));
        assert!(!can_stamp(
            b"%PDF-1.7\nstartxref\n111\n%%EOF\n1 0 obj\nendobj\n%%EOF\n"
        ));
        assert!(!can_stamp(b"%PDF-1.7\nstartxref\nbad\n%%EOF\n"));
        Ok(())
    }

    #[test]
    fn only_unchanged_pages_inherit_completion() -> Result<()> {
        for (op, at, len, after) in [
            ("move", 1, 4, vec![1, 2, 3]),
            ("delete", 0, 2, vec![1]),
            ("extract", 0, 2, vec![1, 2]),
            ("insert", 1, 6, vec![1, 4, 6]),
            ("split", 0, 6, vec![1]),
            ("rotate", 0, 4, vec![1]),
            ("crop", 0, 4, vec![1]),
        ] {
            let cmd = PageEdit {
                action: op.into(),
                pages: vec![2, 4],
                at,
                ..Default::default()
            };
            let map = page_map(4, &cmd, len)?;
            assert_eq!(
                remap(&Completed::from([1, 2, 4]), &map),
                after.into_iter().collect(),
                "{op}"
            );
        }
        Ok(())
    }
}
