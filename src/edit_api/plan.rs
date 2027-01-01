//! Text plans are created in the isolated worker from the current page. Never
//! trust a client-supplied source string, visibility flag or deletion range.
use super::{Rect, parse};
use crate::pdf::{Document, Element, Overlay, validate_box};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Add,
    Replace,
    Move,
    Delete,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TextEdit {
    page: usize,
    action: Action,
    object_id: Option<i32>,
    text: Option<String>,
    bbox: Option<Rect>,
    color: Option<[u8; 3]>,
    white_background: Option<bool>,
}

fn parse_text(args: &Value) -> Result<TextEdit> {
    use Action::*;
    let q: TextEdit = parse(args.clone())?;
    ensure!(
        q.page > 0
            && q.object_id.is_none_or(|id| id >= 0)
            && q.object_id.is_some() == (q.action != Add),
        "変更・移動・削除にはページ上の文字IDが必要です。追加時は省略します。"
    );
    ensure!(
        q.text.is_some() == matches!(q.action, Add | Replace)
            && q.white_background.is_none_or(|_| q.action == Add)
            && (q.action != Delete || (q.color.is_none() && q.bbox.is_none()))
            && (!matches!(q.action, Add | Move) || q.bbox.is_some()),
        "文字操作に必要な引数を確認してください。"
    );
    if let Some(text) = q.text.as_deref() {
        ensure!(
            !text.trim().is_empty()
                && !text.contains('\0')
                && text.encode_utf16().count() <= 500_000,
            "文字列が空か、長すぎます。文字の削除には delete を使います。"
        );
    }
    Ok(q)
}

pub(super) fn text_target(args: &Value) -> Result<(usize, Option<Rect>)> {
    let q = parse_text(args)?;
    Ok((q.page, q.bbox))
}

pub(crate) fn text_lines(doc: &Document, args: &Value, note: bool) -> Result<Vec<Overlay>> {
    let q = parse_text(args)?;
    let page = q.page;
    let size = doc.points(page)?;
    let cover = q.white_background.unwrap_or(false);
    ensure!(
        !note || (q.action == Action::Add && !cover),
        "注釈では本文を変更できません。"
    );
    ensure!(
        doc.extract || (!cover && matches!(q.action, Action::Add | Action::Replace)),
        "コピーが制限されているため、この操作はできません。"
    );
    let content = if q.object_id.is_some() || cover {
        Some(if doc.extract {
            doc.content(page, true)?
        } else {
            doc.edit_bounds(page)?
        })
    } else {
        None
    };
    let source = match q.object_id {
        Some(id) => Some(
            content
                .as_ref()
                .and_then(|c| {
                    c.objects
                        .iter()
                        .find(|row| row.kind == "text" && row.id == id)
                })
                .context("選択した文字が見つかりません。ページと文字IDを確認してください。")?,
        ),
        None => None,
    };
    let bbox = q
        .bbox
        .or_else(|| source.map(|row| row.bbox))
        .context("文字の範囲が必要です。")?;
    if q.bbox.is_some() {
        validate_box(size, bbox)?;
    }
    let [l, t, r, b] = bbox;
    if cover {
        let c = content.as_ref().context("既存の文字を確認できません。")?;
        ensure!(
            !c.boxes
                .iter()
                .flatten()
                .any(|&[x, y, u, v]| x < r && u > l && y < b && v > t),
            "白い背景の範囲に既存の文字があります。文字を選択して変更してください。"
        );
    }
    let text = match q.action {
        Action::Delete => "",
        Action::Move => source.context("文字を選択してください。")?.text.as_str(),
        _ => q.text.as_deref().context("文字を入力してください。")?,
    };
    let text = text.replace('\r', "");
    let count = text.split('\n').count();
    if q.action != Action::Delete {
        Overlay::validate_frame(bbox, count)?;
    }
    Ok(text
        .split('\n')
        .enumerate()
        .map(|(i, value)| Overlay {
            page,
            text: value.to_owned(),
            bbox: Overlay::row_box(bbox, i, count),
            visible: !source.is_some_and(|row| row.hidden),
            cover,
            color: q.color.or(Some([20, 26, 34])),
            angle: 0,
            // The worker verifies all rows against the original and
            // deduplicates the ID before removing that object once.
            replace: q.object_id,
            insert_at: None,
        })
        .collect())
}

pub(super) fn check_replacement(from: &str, to: &str) -> Result<()> {
    ensure!(
        !from.is_empty() && from != to,
        "異なる検索語と置換後の文字を指定してください。"
    );
    ensure!(
        !from.contains('\0')
            && !to.contains(['\0', '\r', '\n'])
            && from.encode_utf16().count() <= 500_000
            && to.encode_utf16().count() <= 500_000,
        "置換文字の内容か長さを確認してください。"
    );
    Ok(())
}

pub(crate) fn replacement_plan(
    page: usize,
    rows: &[Element],
    print_only: bool,
    from: &str,
    to: &str,
) -> Result<Value> {
    check_replacement(from, to)?;
    let mut count = 0;
    let mut lines = Vec::new();
    // Check the expansion budget before allocating replacement strings.
    let mut bytes_left: usize = 6 * 1024 * 1024;
    for row in rows {
        if row.kind != "text" || (print_only && row.hidden) {
            continue;
        }
        let hits = row.text.matches(from).count();
        if hits == 0 {
            continue;
        }
        let bytes =
            (row.text.len() - hits * from.len()).saturating_add(hits.saturating_mul(to.len()));
        bytes_left = bytes_left
            .checked_sub(bytes)
            .context("置換結果が大きすぎます。置換範囲を狭めてください。")?;
        count += hits;
        let text = row.text.replace(from, to);
        if !text.trim().is_empty() {
            Overlay::validate_frame(row.bbox, 1)?;
        }
        lines.push(json!({"page":page, "text":text, "bbox":row.bbox,
            "visible":!row.hidden, "replace":row.id}));
    }
    Ok(json!({"count":count,"lines":lines}))
}

#[cfg(test)]
mod tests {
    use super::{check_replacement, replacement_plan};

    #[test]
    fn replacement_rejects_line_breaks_before_preview() {
        for to in ["a\nb", "a\rb", "a\r\nb", "a\n", "\r"] {
            assert!(check_replacement("x", to).is_err(), "{to:?}");
            assert!(replacement_plan(1, &[], false, "x", to).is_err(), "{to:?}");
        }
        for to in ["", "a b", "置換"] {
            assert!(check_replacement("x", to).is_ok(), "{to:?}");
            assert!(replacement_plan(1, &[], false, "x", to).is_ok(), "{to:?}");
        }
    }
}
