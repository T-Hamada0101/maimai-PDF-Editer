//! Typed edit requests. Only the host resolves paths and attaches the document
//! and revision. The worker re-checks object IDs on its current PDF snapshot.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::collections::BTreeSet;

mod plan;
mod search;
mod tools;

pub(crate) use plan::{replacement_plan, text_lines};
pub(crate) use search::search_hits;
pub(crate) use tools::tools;

type Rect = [f32; 4];
const MAX_PAGES: usize = 10_000;
const MAX_HITS: usize = 1_000;
const MAX_TERM_BYTES: usize = 1_024; // Also accepted by ocrFind.

#[derive(Debug)]
pub(crate) enum Command {
    Worker {
        op: &'static str,
        body: Value,
        input: Option<String>,
    },
    Search {
        pages: Vec<usize>,
        term: String,
        include_ocr: bool,
        limit: usize,
    },
    Replace {
        pages: Vec<usize>,
        from: String,
        to: String,
        preview: bool,
    },
}

fn worker(op: &'static str, body: Value) -> Command {
    Command::Worker {
        op,
        body,
        input: None,
    }
}

fn with_file(op: &'static str, body: Value, path: String) -> Result<Command> {
    ensure!(
        !path.trim().is_empty() && !path.contains('\0'),
        "入力ファイルを指定してください。"
    );
    Ok(Command::Worker {
        op,
        body,
        input: Some(path),
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Search {
    pages: Option<Vec<usize>>,
    term: String,
    include_ocr: Option<bool>,
    limit: Option<usize>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Replace {
    pages: Option<Vec<usize>>,
    from: String,
    to: String,
    preview: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Text,
    Images,
    Figures,
    All,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Objects {
    page: usize,
    kind: Kind,
}

#[derive(Deserialize)]
#[serde(untagged, deny_unknown_fields)]
enum Area {
    Region { page: usize, bbox: Rect },
    Image { page: usize, object_id: i32 },
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum ImageAction {
    Add {
        path: String,
        bbox: Rect,
    },
    Replace {
        object_id: i32,
        path: String,
        bbox: Rect,
    },
    Move {
        object_id: i32,
        bbox: Rect,
        #[serde(default)]
        visible_only: bool,
    },
    Delete {
        object_id: i32,
    },
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum PageAction {
    Rotate {
        angle: i32,
    },
    Crop {
        margins: Rect,
    },
    Split {
        vertical: bool,
        #[serde(default)]
        reverse: bool,
        fraction: Option<f64>,
    },
    Move {
        at: usize,
    },
    Delete {},
    Blank {
        at: usize,
    },
    Insert {
        at: usize,
        path: String,
    },
    AppendImage {
        at: usize,
        path: String,
    },
    Number {
        start: Option<usize>,
        size: Option<f64>,
        position: Option<Position>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Position {
    Left,
    Bottom,
    Right,
    Top,
}

struct Pages<'a>(&'a [Value]);

impl Pages<'_> {
    fn one(&self, n: usize) -> Result<()> {
        ensure!((1..=self.0.len()).contains(&n), "ページ番号が範囲外です。");
        Ok(())
    }

    fn selected(&self, pages: Option<Vec<usize>>) -> Result<Vec<usize>> {
        let Some(pages) = pages else {
            return Ok((1..=self.0.len()).collect());
        };
        let mut seen = BTreeSet::new();
        ensure!(!pages.is_empty(), "対象ページを選択してください。");
        for &n in &pages {
            self.one(n)?;
            ensure!(seen.insert(n), "ページ番号が重複しています。");
        }
        Ok(pages)
    }

    fn points(&self, n: usize) -> Result<[f32; 2]> {
        self.one(n)?;
        let size = &self.0[n - 1];
        let pt = |k: &str| -> Result<f32> {
            let n = (size[k].as_f64().context("ページの大きさが不明です。")? * 72. / 25.4) as f32;
            ensure!(n.is_finite() && n > 0., "ページの大きさが不正です。");
            Ok(n)
        };
        Ok([pt("w")?, pt("h")?])
    }

    fn rect(&self, n: usize, bbox: Rect) -> Result<()> {
        crate::pdf::validate_box(self.points(n)?, bbox)
    }
}

fn parse<T: DeserializeOwned>(args: Value) -> Result<T> {
    serde_json::from_value(args).context("引数の名前・形式・必須項目を確認してください。")
}

pub(crate) fn prepare(tool: &str, args: &Value, meta: &Value) -> Result<Command> {
    // Protected documents may allow temporary print edits or screen review.
    // Neither grant is a capability to read or change the document over MCP.
    ensure!(
        meta["protected"] == false && meta["extract"] == true,
        "この文書を AI から読み取り・編集することはできません。"
    );
    let pages = Pages(meta["sizes"].as_array().context("PDFを開いてください。")?);
    ensure!(
        (1..=MAX_PAGES).contains(&pages.0.len()),
        "ページ数が範囲外です。"
    );
    ensure!(
        args.as_object()
            .is_some_and(|a| a.values().all(|v| !v.is_null())),
        "引数はオブジェクトで指定してください。未指定の項目は省略します。"
    );
    match tool {
        "pdf_search" => {
            let q: Search = parse(args.clone())?;
            let limit = q.limit.unwrap_or(100);
            ensure!(
                (1..=MAX_HITS).contains(&limit),
                "検索件数は1～1000件で指定してください。"
            );
            ensure!(
                q.term.len() <= MAX_TERM_BYTES && !search::fold(&q.term).is_empty(),
                "検索語を空白以外の文字で1024バイト以内にしてください。"
            );
            Ok(Command::Search {
                pages: pages.selected(q.pages)?,
                term: q.term,
                include_ocr: q.include_ocr.unwrap_or(true),
                limit,
            })
        }
        "pdf_text_replace_all" => {
            let q: Replace = parse(args.clone())?;
            plan::check_replacement(&q.from, &q.to)?;
            Ok(Command::Replace {
                pages: pages.selected(q.pages)?,
                from: q.from,
                to: q.to,
                preview: q.preview.unwrap_or(true),
            })
        }
        "pdf_objects" => {
            let Objects { page, kind } = parse(args.clone())?;
            pages.one(page)?;
            Ok(match kind {
                Kind::Text => worker("content", json!({"page":page,"detail":true})),
                Kind::Images => worker("imageBoxes", json!({"page":page})),
                Kind::Figures => worker("figureBoxes", json!({"page":page})),
                Kind::All => worker("objectBoxes", json!({"page":page})),
            })
        }
        "pdf_area_image" => match parse(args.clone())? {
            Area::Image { page, object_id } => {
                pages.one(page)?;
                Ok(worker(
                    "imageCopy",
                    json!({"page":page,"objectId":object_id}),
                ))
            }
            Area::Region {
                page,
                bbox: [l, t, r, b],
            } => {
                let [w, h] = pages.points(page)?;
                ensure!(
                    l >= 0. && t >= 0. && l < r && t < b && r <= w && b <= h,
                    "コピー範囲がページ内に収まっていません。"
                );
                Ok(worker("areaCopy", json!({"page":page,"bbox":[l,t,r,b]})))
            }
        },
        "pdf_text_edit" => {
            let (page, bbox) = plan::text_target(args)?;
            pages.one(page)?;
            if let Some(rect) = bbox {
                pages.rect(page, rect)?;
            }
            Ok(worker("overlay", json!({"textEdit":args})))
        }
        "pdf_image_edit" => {
            let mut args = args.clone();
            let page = parse(args["page"].take())?;
            pages.one(page)?;
            args.as_object_mut().unwrap().remove("page");
            image_edit(&pages, page, parse(args)?)
        }
        "pdf_page_edit" => {
            let mut args = args.clone();
            let ns = pages.selected(Some(parse(args["pages"].take())?))?;
            args.as_object_mut().unwrap().remove("pages");
            page_edit(&pages, ns, parse(args)?)
        }
        _ => bail!("未対応の編集ツールです。"),
    }
}

fn image_edit(pages: &Pages<'_>, page: usize, action: ImageAction) -> Result<Command> {
    match action {
        ImageAction::Add { path, bbox } => {
            pages.rect(page, bbox)?;
            with_file(
                "image",
                json!({"page":page,"action":"add","bbox":bbox}),
                path,
            )
        }
        ImageAction::Replace {
            object_id,
            path,
            bbox,
        } => {
            pages.rect(page, bbox)?;
            with_file(
                "image",
                json!({"page":page,"action":"replace","bbox":bbox,"objectId":object_id}),
                path,
            )
        }
        ImageAction::Move {
            object_id,
            bbox,
            visible_only,
        } => {
            pages.rect(page, bbox)?;
            Ok(worker(
                "image",
                json!({"page":page,"action":"move","bbox":bbox,
                "objectId":object_id,"visibleOnly":visible_only}),
            ))
        }
        ImageAction::Delete { object_id } => {
            // The native delete uses only the image ID. It ignores this rectangle.
            Ok(worker(
                "image",
                json!({"page":page,"action":"delete","objectId":object_id,
                "bbox":[0,0,0,0]}),
            ))
        }
    }
}

fn page_edit(pages: &Pages<'_>, ns: Vec<usize>, action: PageAction) -> Result<Command> {
    let count = pages.0.len();
    // Public destinations are one-based. Internally insertion uses a gap
    // before/after pages, whereas move already uses a one-based destination.
    let gap = |at: usize| -> Result<usize> {
        ensure!(
            ns.len() == 1,
            "挿入時は基準ページを1ページ指定してください。"
        );
        ensure!(
            count < MAX_PAGES && (1..=count + 1).contains(&at),
            "挿入位置を確認してください。"
        );
        Ok(at - 1)
    };
    let body = match action {
        PageAction::Rotate { angle } => {
            ensure!(
                [90, 180, -90, 270].contains(&angle),
                "回転する角度を確認してください。"
            );
            json!({"action":"rotate","pages":ns,"angle":angle})
        }
        PageAction::Crop {
            margins: [l, t, r, b],
        } => {
            ensure!(
                [l, t, r, b].iter().all(|v| *v >= 0.) && l + t + r + b > 0.,
                "切り取る幅を指定してください。"
            );
            for &n in &ns {
                let [w, h] = pages.points(n)?;
                ensure!(w - l - r > 2. && h - t - b > 2., "余白が大きすぎます。");
            }
            json!({"action":"crop","pages":ns,"margins":[l,t,r,b]})
        }
        PageAction::Split {
            vertical,
            reverse,
            fraction,
        } => {
            let fraction = fraction.unwrap_or(0.5);
            ensure!(
                (0.05..=0.95).contains(&fraction),
                "分割位置は5～95%で指定してください。"
            );
            ensure!(count + ns.len() <= MAX_PAGES, "ページ数の上限を超えます。");
            json!({"action":"split","pages":ns,"vertical":vertical,"reverse":reverse,"fraction":fraction})
        }
        PageAction::Move { at } => {
            ensure!(
                (1..=count - ns.len() + 1).contains(&at),
                "移動先を確認してください。"
            );
            json!({"action":"move","pages":ns,"at":at})
        }
        PageAction::Delete {} => {
            ensure!(ns.len() < count, "全ページを削除することはできません。");
            json!({"action":"delete","pages":ns})
        }
        PageAction::Blank { at } => json!({"action":"blank","pages":ns,"at":gap(at)?}),
        PageAction::Insert { at, path } => {
            return with_file(
                "pages",
                json!({"action":"insert","pages":ns,"at":gap(at)?}),
                path,
            );
        }
        PageAction::AppendImage { at, path } => {
            return with_file(
                "pages",
                json!({"action":"appendImage","pages":ns,"at":gap(at)?}),
                path,
            );
        }
        PageAction::Number {
            start,
            size,
            position,
        } => {
            let first = start.unwrap_or(1);
            let size = size.unwrap_or(11.);
            let pos = position.unwrap_or(Position::Bottom);
            ensure!(
                first <= 99_999 && (6.0..=48.0).contains(&size),
                "開始番号と文字サイズを確認してください。"
            );
            let mut lines = Vec::with_capacity(ns.len());
            for (i, page) in ns.iter().copied().enumerate() {
                let [w, h] = pages.points(page)?;
                let text = (first + i).to_string();
                let width = text.len() as f64 * size * 0.64;
                let x = match pos {
                    Position::Left => 20.,
                    Position::Right => f64::from(w) - width - 20.,
                    _ => (f64::from(w) - width) / 2.,
                };
                let y = if matches!(pos, Position::Top) {
                    16.
                } else {
                    f64::from(h) - 16. - size
                };
                let bbox = [x as f32, y as f32, (x + width) as f32, (y + size) as f32];
                pages.rect(page, bbox)?;
                lines.push(json!({"page":page,"text":text,"bbox":bbox,"visible":true}));
            }
            return Ok(worker("overlay", json!({"lines":lines})));
        }
    };
    Ok(worker("pages", body))
}

#[cfg(test)]
mod tests;
