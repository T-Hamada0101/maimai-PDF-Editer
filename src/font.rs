//! Private names for embedded TrueType subsets. Different revisions can
//! have the same family but completely different CID -> glyph assignments.
//! PDFium may reuse the old font resource if the base names are identical.
//! Only the output of subsetter on a Windows system font reaches this code.
use anyhow::{Context, Result, ensure};
use sha2::{Digest, Sha256};

fn u16at(data: &[u8], off: usize) -> Result<usize> {
    Ok(u16::from_be_bytes(
        data.get(off..off + 2)
            .context("Invalid font directory")?
            .try_into()?,
    ) as usize)
}
fn u32at(data: &[u8], off: usize) -> Result<usize> {
    Ok(u32::from_be_bytes(
        data.get(off..off + 4)
            .context("Invalid sfnt table")?
            .try_into()?,
    ) as usize)
}
fn sum(data: &[u8]) -> u32 {
    data.as_chunks::<4>()
        .0
        .iter()
        .fold(0u32, |v, w| v.wrapping_add(u32::from_be_bytes(*w)))
}

pub fn is_editor_subset(name: &[u8]) -> bool {
    // The same six-letter subset prefix and digest suffix emitted in label().
    (25..=56).contains(&name.len())
        && name[6] == b'+'
        && name[..6].iter().all(u8::is_ascii_uppercase)
        && name[7..name.len() - 17]
            .iter()
            .all(u8::is_ascii_alphanumeric)
        && name[name.len() - 17] == b'-'
        && name[name.len() - 16..]
            .iter()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_lowercase())
}

pub fn label(file: &mut Vec<u8>, cmap: &str, base: &str) -> Result<()> {
    let mut hash = Sha256::new();
    hash.update(&file[..]);
    hash.update(cmap.as_bytes());
    let digest = hash.finalize();
    let tag: String = digest[..6]
        .iter()
        .map(|&byte| char::from(b'A' + byte % 26))
        .collect();
    let suffix = format!("{:016X}", u64::from_be_bytes(digest[6..14].try_into()?));
    let family: String = base
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(32)
        .collect();
    let name = format!("{tag}+{family}-{suffix}");
    let utf16: Vec<_> = name.encode_utf16().flat_map(|u| u.to_be_bytes()).collect();

    let count = u16at(file, 4)?;
    ensure!(
        file.len() >= 12 + count * 16 && file.len().is_multiple_of(4),
        "Invalid subset"
    );
    let directory: Vec<_> = (0..count).map(|i| 12 + 16 * i).collect();
    let entry = |key: &[u8]| {
        directory
            .iter()
            .copied()
            .find(|&i| &file[i..i + 4] == key)
            .context("Required TrueType table missing")
    };
    let names = entry(b"name")?;
    let head = entry(b"head")?;
    let offset = u32at(file, names + 8)?;
    let length = u32at(file, names + 12)?;
    let mut table = file
        .get(offset..offset + length)
        .context("Bad name table")?
        .to_vec();
    let records = u16at(&table, 2)?;
    let strings = u16at(&table, 4)?;
    ensure!(
        strings >= 6 + 12 * records && strings <= table.len(),
        "Bad name record count"
    );
    let pos = table.len() - strings;
    table.extend_from_slice(&utf16);
    table.extend_from_slice(name.as_bytes());
    ensure!(
        table.len() - strings <= u16::MAX as usize,
        "Subset name overflow"
    );
    // Preserve copyright, licensing, trademark and attribution strings.
    for i in 0..records {
        let at = 6 + i * 12;
        if !matches!(u16at(&table, at + 6)?, 1 | 3 | 4 | 6 | 16 | 18 | 21) {
            continue;
        }
        let (start, n) = match u16at(&table, at)? {
            0 | 3 => (pos, utf16.len()),
            1 => (pos + utf16.len(), name.len()),
            _ => continue,
        };
        table[at + 8..at + 10].copy_from_slice(&(n as u16).to_be_bytes());
        table[at + 10..at + 12].copy_from_slice(&(start as u16).to_be_bytes());
    }
    file[names + 12..names + 16].copy_from_slice(&(table.len() as u32).to_be_bytes());
    table.resize(table.len().next_multiple_of(4), 0);
    let old_len = length.next_multiple_of(4);
    ensure!(
        offset >= 12 + count * 16 && offset + old_len <= file.len(),
        "Invalid name table padding"
    );
    let delta = table.len() - old_len;
    file[names + 4..names + 8].copy_from_slice(&sum(&table).to_be_bytes());
    for i in directory {
        let off = u32at(file, i + 8)?;
        if off > offset {
            file[i + 8..i + 12].copy_from_slice(&u32::try_from(off + delta)?.to_be_bytes());
        }
    }
    file.splice(offset..offset + old_len, table);
    let adjust = u32at(file, head + 8)? + 8;
    file.get_mut(adjust..adjust + 4)
        .context("Invalid head table")?
        .fill(0);
    let value = 0xb1b0_afbau32.wrapping_sub(sum(file));
    file[adjust..adjust + 4].copy_from_slice(&value.to_be_bytes());
    ensure!(
        sum(file) == 0xb1b0_afba && ttf_parser::Face::parse(file, 0).is_ok(),
        "Font subset verification failed"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_editor_subset;

    #[test]
    fn distinguish_our_legacy_subset_from_ordinary_embedded_fonts() {
        assert!(is_editor_subset(b"SLDTSG+Meiryo-12BD6AA2DFDACEDE"));
        assert!(!is_editor_subset(b""));
        assert!(!is_editor_subset(b"Meiryo"));
        assert!(!is_editor_subset(b"SLDTSG+Meiryo"));
        assert!(!is_editor_subset(b"SlDTSG+Meiryo-12BD6AA2DFDACEDE"));
        assert!(!is_editor_subset(b"SLDTSG+Meiryo-12BD6AA2DFDACEZZ"));
    }
}
