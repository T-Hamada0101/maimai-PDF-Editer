//! Self-contained HTML. The transparent text is the selection/search surface
//! for each visible line. The ink travels with the line and needs no fonts.
use super::{
    fixed::{Ink, Layers, LayoutBudget, LayoutPage, Tile},
    *,
};

pub(super) fn fixed_html(
    doc: &Document,
    pages: &[usize],
    dpi: u64,
    q: &Value,
) -> Result<(Value, Vec<u8>)> {
    let mut html = String::from(
        r##"<!doctype html><html lang="ja"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'"><title>PDF レイアウト</title><style>
*{box-sizing:border-box}body{margin:0;background:#eaedf2;color:#24354b;font:14px system-ui,sans-serif}
nav{display:flex;align-items:center;gap:6px;overflow:auto;white-space:nowrap;padding:8px 16px;background:white;border-bottom:1px solid #ccd5df}
nav strong{margin-right:8px}a{color:#075db1;text-decoration:none;border-radius:4px;padding:4px 9px}
a:hover,a:focus-visible{background:#e6f1ff;text-decoration:underline}
section{max-width:100%;margin:16px auto;background:white;box-shadow:0 1px 6px #10264226;break-inside:avoid}
svg{display:block;width:100%;height:auto}image{user-select:none}text{fill:transparent;white-space:pre;cursor:text;user-select:text}
text::selection{background:#2474ef55;color:transparent}
@media print{nav{display:none}body{background:white}section{margin:0;box-shadow:none;break-after:page}section:last-child{break-after:auto}svg{max-height:100vh}}
"##,
    );
    for &n in pages {
        let [w, h] = doc.points(n)?;
        writeln!(
            html,
            "@page p{n}{{size:{w:.3}pt {h:.3}pt;margin:0}} #p{n}{{page:p{n};width:{w:.3}pt}}"
        )?;
    }
    html.push_str("</style><body><nav aria-label=\"原稿ページ\"><strong>ページ</strong>");
    for &n in pages {
        write!(html, r##"<a href="#p{n}">{n}</a>"##)?
    }
    html.push_str("</nav><main>");
    let mut budget = LayoutBudget::default();
    for &n in pages {
        let page = budget.extract(
            doc,
            n,
            dpi,
            &q["recognized"][n.to_string()],
            Layers::Original,
        )?;
        write_page(&mut html, &page)?;
        ensure!(
            html.len() < LIMIT,
            "HTML が大きすぎます。対象ページを分けてください。"
        );
    }
    html.push_str("</main></body></html>");
    Ok((budget.report(), html.into_bytes()))
}
fn image(html: &mut String, tile: &Tile, kind: &str) -> Result<()> {
    let [x, y, r, b] = tile.rect;
    ensure!(
        html.len() + tile.png.len().div_ceil(3) * 4 + 256 < LIMIT,
        "HTML が大きすぎます。対象ページを分けてください。"
    );
    write!(
        html,
        r#"<image class="{kind}" x="{x}" y="{y}" width="{}" height="{}" preserveAspectRatio="none" aria-hidden="true" href="data:image/png;base64,"#,
        r - x,
        b - y
    )?;
    STANDARD.encode_string(&tile.png, html);
    html.push_str("\"/>");
    Ok(())
}
fn write_page(html: &mut String, page: &LayoutPage) -> Result<()> {
    let n = page.number;
    let [w, h] = page.grid;
    let [pw, ph] = page.points;
    let (sx, sy) = (w as f32 / pw, h as f32 / ph);
    writeln!(
        html,
        r#"<section id="p{n}" aria-label="原稿 {n} ページ"><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}">"#
    )?;
    image(html, &page.background, "paper")?;
    for (i, figure) in page.figures.iter().enumerate() {
        write!(html, r#"<g role="img" aria-label="図 {}">"#, i + 1)?;
        image(html, figure, "figure")?;
        html.push_str("</g>\n");
    }
    for line in &page.lines {
        let [x, y, r, b] = line.bounds;
        let role = if line.ocr {
            "ocr"
        } else if matches!(line.ink, Ink::Original(_)) {
            "line"
        } else {
            "label"
        };
        let [red, green, blue] = line.rgb;
        write!(html, r#"<g class="{role}" data-color="#)?;
        write!(html, "\"#{red:02x}{green:02x}{blue:02x}\">")?;
        if let Ink::Original(ink) = &line.ink {
            image(html, ink, "ink")?
        }
        let size = (line.em.min(1.3 * (b - y)) * sy).max(0.1);
        let y = (y + b) * 0.5 * sy + size * 0.34;
        writeln!(
            html,
            r#"<text x="{:.3}" y="{y:.3}" font-size="{size:.3}" font-weight="{}" textLength="{:.3}" lengthAdjust="spacingAndGlyphs">{}</text></g>"#,
            x * sx,
            if line.bold { 700 } else { 400 },
            (r - x) * sx,
            escape(&line.text)
        )?;
    }
    html.push_str("</svg></section>\n");
    Ok(())
}
