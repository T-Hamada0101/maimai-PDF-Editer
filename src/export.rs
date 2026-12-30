//! Offline conversion. Text, optional artwork and OCR results are assembled
//! in the PDF worker and only the final user-initiated export leaves it.
#[path = "export_layout.rs"]
mod fixed;
#[path = "export_html.rs"]
mod html;
#[path = "export_images.rs"]
mod images;
#[path = "export_office.rs"]
mod office;
#[path = "export_pptx.rs"]
mod pptx;
use crate::pdf::Document;
use anyhow::{Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use images::{ImageBudget, Picture, Pictures};
use serde_json::{Value, json};
use std::{
    fmt::Write as _,
    io::{Cursor, Write},
};
use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

type Archive = ZipWriter<Cursor<Vec<u8>>>;
const LIMIT: usize = 384 * 1024 * 1024;
pub fn extension(op: &str, q: &Value) -> Result<&'static str> {
    if op == "textFile" {
        return Ok("txt");
    }
    let many = q["pages"].as_array().is_some_and(|p| p.len() > 1);
    let images = Pictures::parse(q)?;
    if !q["layout"].is_null() || q["format"] == "pptx" {
        let layout_ok = match q["format"].as_str() {
            Some("html") => q["layout"] == "preserve",
            Some("pptx") => {
                q["layout"].is_null() || q["layout"] == "preserve" || q["layout"] == "faithful"
            }
            _ => false,
        };
        ensure!(
            layout_ok && images == Pictures::None && q["omitFigures"].is_null(),
            "レイアウトの指定が不正です。"
        );
    }
    match q["format"].as_str() {
        Some("md" | "txt") if images != Pictures::None => Ok("zip"),
        Some("jpg" | "png") if many => Ok("zip"),
        Some("jpg") => Ok("jpg"),
        Some("png") => Ok("png"),
        Some("docx") => Ok("docx"),
        Some("pptx") => Ok("pptx"),
        Some("xlsx") => Ok("xlsx"),
        Some("md") => Ok("md"),
        Some("html") => Ok("html"),
        Some("txt") => Ok("txt"),
        _ => bail!("出力形式が不正です。"),
    }
}

fn escape(text: &str) -> String {
    let mut escaped = String::new();
    for c in text.chars() {
        match c {
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '&' => escaped.push_str("&amp;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            '\t' | '\r' | '\n' => escaped.push(c),
            '\u{fffe}' | '\u{ffff}' => {}
            _ if !c.is_control() => escaped.push(c),
            _ => {}
        }
    }
    escaped
}
fn add(dest: &mut Archive, name: &str, data: &[u8], binary: bool) -> Result<()> {
    let method = if binary {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    };
    dest.start_file(
        name,
        SimpleFileOptions::default().compression_method(method),
    )?;
    dest.write_all(data)?;
    Ok(())
}

struct PageText {
    page: usize,
    text: String,
    pictures: Vec<Picture>,
}
fn text_file(pages: &[PageText], fmt: &str, mode: Pictures, used_ocr: bool) -> Result<Vec<u8>> {
    if !pages
        .iter()
        .any(|p| !p.text.trim().is_empty() || !p.pictures.is_empty())
    {
        if used_ocr {
            if mode == Pictures::Figures {
                bail!(
                    "写真・図や文字が見つかりませんでした。対象ページを確認するか、画像の範囲で「ページ全体」を選んでください。"
                );
            }
            bail!("OCR でも文字を取得できませんでした。対象ページと原稿の向きを確認してください。");
        }
        if mode == Pictures::Figures {
            bail!(
                "写真・図と本文を取得できませんでした。「ページ全体」または「画像内の文字も OCR」を選択してください。"
            );
        }
        bail!("文字を取得できませんでした。簡易出力の「画像内の文字も OCR」をオンにしてください。");
    }
    let mut body = String::new();
    match fmt {
        "docx" | "xlsx" => return office::office(pages, fmt == "xlsx"),
        "txt" => {
            for (i, p) in pages.iter().enumerate() {
                if i != 0 {
                    body.push_str("\r\n\u{c}\r\n")
                }
                body.push_str(&p.text.replace('\r', "").replace('\n', "\r\n"));
                for pic in &p.pictures {
                    write!(body, "\r\n[{}] images/{}", pic.label, pic.name)?;
                }
            }
        }
        "md" => {
            for p in pages {
                writeln!(body, "## {} ページ\n", p.page)?;
                for line in p.text.lines() {
                    writeln!(body, "    {line}")?;
                }
                body.push('\n');
                for pic in &p.pictures {
                    writeln!(body, "![{}](images/{})\n", pic.label, pic.name)?;
                }
            }
        }
        "html" => {
            body.push_str(r#"<!doctype html><html lang="ja"><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:"><title>PDF 文書</title><style>body{max-width:52em;margin:3em auto;padding:0 1.25em;font:16px/1.8 system-ui;color:#162434}section{white-space:pre-wrap;overflow-wrap:anywhere;break-before:page}a{margin-right:1em}h2{color:#095db4;border-bottom:1px solid #bccde1}figure{margin:1.2em 0;break-inside:avoid}img{display:block;max-width:100%;height:auto;margin:auto}figcaption{text-align:center;font-size:.86em;color:#54657a}</style><nav>"#);
            for p in pages {
                let n = p.page;
                write!(body, r##"<a href="#p{n}">{n}</a>"##)?;
            }
            body.push_str("</nav>");
            for p in pages {
                let n = p.page;
                write!(
                    body,
                    r#"<section id="p{n}"><h2>{n} ページ</h2>{}"#,
                    escape(&p.text)
                )?;
                for pic in &p.pictures {
                    let label = &pic.label;
                    ensure!(
                        body.len() + pic.data.len().div_ceil(3) * 4 + 512 < LIMIT,
                        "画像が大きすぎます。ページを分けるか、解像度を下げてください。"
                    );
                    write!(
                        body,
                        r#"<figure><img loading="lazy" alt="{label}" src="data:image/png;base64,"#
                    )?;
                    STANDARD.encode_string(&pic.data, &mut body);
                    write!(body, r#""><figcaption>{label}</figcaption></figure>"#)?;
                }
                body.push_str("</section>");
            }
            body.push_str("</html>");
        }
        _ => bail!("未対応の形式です。"),
    }
    if matches!(fmt, "txt" | "md") && mode != Pictures::None {
        let mut zip = Archive::new(Cursor::new(Vec::new()));
        add(&mut zip, &format!("本文.{fmt}"), body.as_bytes(), false)?;
        for pic in pages.iter().flat_map(|p| &p.pictures) {
            add(&mut zip, &format!("images/{}", pic.name), &pic.data, true)?;
        }
        return Ok(zip.finish()?.into_inner());
    }
    Ok(body.into_bytes())
}

pub fn build(doc: &Document, q: &Value) -> Result<(Value, Vec<u8>)> {
    ensure!(
        !doc.protected && doc.extract,
        "保護された文書は書き出せません。"
    );
    let ext = extension("export", q)?;
    let pages: Vec<usize> = serde_json::from_value(q["pages"].clone())?;
    ensure!(
        !pages.is_empty()
            && pages.len() <= doc.sizes.len()
            && pages.windows(2).all(|p| p[0] < p[1])
            && pages[0] >= 1
            && *pages.last().unwrap() <= doc.sizes.len(),
        "ページ範囲を確認してください。"
    );
    let fmt = q["format"].as_str().unwrap();
    let mode = Pictures::parse(q)?;
    let dpi = q["dpi"].as_u64().unwrap_or(150);
    if matches!(fmt, "png" | "jpg" | "pptx") || mode != Pictures::None || !q["layout"].is_null() {
        ensure!(
            [96, 150, 200, 240, 300].contains(&dpi),
            "解像度が不正です。"
        );
    }
    if fmt == "pptx" {
        return pptx::presentation(doc, &pages, dpi, q);
    }
    if q["layout"] == "preserve" {
        return html::fixed_html(doc, &pages, dpi, q);
    }
    if matches!(fmt, "png" | "jpg") {
        ensure!(
            mode == Pictures::None,
            "画像形式に追加画像は指定できません。"
        );
        let mut zip = Archive::new(Cursor::new(Vec::new()));
        let mut size = 0;
        for n in pages {
            let [w, h] = doc.points(n)?;
            let edge = (w.max(h) * dpi as f32 / 72.).round() as u32;
            let mut data = Vec::new();
            if fmt == "png" {
                data = doc.render(n, edge, true)?;
            } else {
                let image = doc.raster(n, edge, true)?;
                let rgb = image
                    .pixels
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .flat_map(|[b, g, r, _]| [*r, *g, *b])
                    .collect::<Vec<_>>();
                image::codecs::jpeg::JpegEncoder::new_with_quality(&mut data, 92).encode(
                    &rgb,
                    image.width as u32,
                    image.height as u32,
                    image::ExtendedColorType::Rgb8,
                )?;
            }
            size += data.len();
            ensure!(
                size < LIMIT,
                "画像の合計が上限を超えました。ページ範囲を分けてください。"
            );
            if ext != "zip" {
                return Ok((json!({}), data));
            }
            add(&mut zip, &format!("page-{n:04}.{fmt}"), &data, true)?;
        }
        return Ok((json!({}), zip.finish()?.into_inner()));
    }
    let mut output = Vec::new();
    let mut budget = ImageBudget::default();
    let mut no_figures = Vec::new();
    let mut blank = Vec::new();
    let mut total = 0;
    for page in pages {
        let mut text = doc.content(page, false)?.text;
        // The OCR pass sends only the spans with no existing text.
        // Preserve native text even on a page which also contains a scan.
        if let Some(extra) = q["recognized"][page.to_string()]
            .as_str()
            .filter(|s| !s.trim().is_empty())
        {
            if text.trim().is_empty() {
                text.clear();
            } else if !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(extra);
        }
        if text.trim().is_empty() {
            blank.push(page)
        }
        total += text.len();
        ensure!(
            total < 32 * 1024 * 1024,
            "テキストが大きすぎます。ページ範囲を分けてください。"
        );
        let omit: Vec<usize> = match q["omitFigures"].get(page.to_string()) {
            Some(ids) => serde_json::from_value(ids.clone())?,
            None => Vec::new(),
        };
        let pictures = budget.collect(doc, page, mode, dpi, &omit)?;
        if mode == Pictures::Figures && pictures.is_empty() && omit.is_empty() {
            no_figures.push(page);
        }
        output.push(PageText {
            page,
            text,
            pictures,
        });
    }
    // OCR includes a key even for a blank page. The main TXT preset has
    // already tried recognition and has no checkbox to turn it on again.
    let used_ocr = q["recognized"].as_object().is_some_and(|r| !r.is_empty());
    let data = text_file(&output, fmt, mode, used_ocr)?;
    ensure!(
        data.len() < LIMIT,
        "出力データが大きすぎます。ページを分けるか、解像度を下げてください。"
    );
    Ok((
        json!({"empty":blank,"images":budget.count,"noFigures":no_figures}),
        data,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn page(page: usize, text: &str) -> PageText {
        PageText {
            page,
            text: text.to_owned(),
            pictures: Vec::new(),
        }
    }
    #[test]
    fn image_delivery_matches_file_extension() {
        for fmt in ["txt", "md", "html", "docx", "xlsx"] {
            let mut q = json!({"format":fmt,"pages":[1,2]});
            assert_eq!(extension("export", &q).unwrap(), fmt);
            for mode in ["figures", "pages"] {
                q["images"] = json!(mode);
                let expected = if matches!(fmt, "txt" | "md") {
                    "zip"
                } else {
                    fmt
                };
                assert_eq!(extension("export", &q).unwrap(), expected);
            }
        }
        assert!(extension("export", &json!({"format":"docx","images":"bogus"})).is_err());
    }
    #[test]
    fn missing_text_names_the_current_ocr_option() {
        let message = text_file(&[page(1, "")], "txt", Pictures::None, false)
            .unwrap_err()
            .to_string();
        assert!(message.contains("画像内の文字も OCR"));
        assert!(include_str!("../ui/export.js").contains("画像内の文字も OCR"));
    }

    #[test]
    fn blank_ocr_result_does_not_point_to_an_unavailable_setting() {
        for mode in [Pictures::None, Pictures::Figures] {
            let message = text_file(&[page(1, "")], "txt", mode, true)
                .unwrap_err()
                .to_string();
            assert!(message.contains("対象ページ"));
            assert!(!message.contains("画像内の文字も OCR"));
        }
    }

    #[test]
    fn text_is_inert_and_preserves_codes() {
        let pages = vec![
            page(7, "<script>\"a\"&日本語\n00123\n=1+2"),
            page(9, "次のページ"),
        ];
        let html =
            String::from_utf8(text_file(&pages, "html", Pictures::None, false).unwrap()).unwrap();
        assert!(!html.contains("<script>"));
        assert!(html.contains("&lt;script&gt;") && html.contains("次のページ"));
        let txt =
            String::from_utf8(text_file(&pages, "txt", Pictures::None, false).unwrap()).unwrap();
        assert!(txt.contains("\u{c}") && txt.contains("00123"));
        for fmt in ["docx", "xlsx"] {
            assert!(
                text_file(&pages, fmt, Pictures::None, false)
                    .unwrap()
                    .starts_with(b"PK")
            );
        }
    }
}
