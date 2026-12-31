//! PowerPoint export, written in the same offline worker as DOCX/XLSX.
//! The slide master is deliberately blank. No templates, macros or links
//! from the source document are carried across.
use super::{
    fixed::{Ink, Layers, LayoutBudget, LayoutPage, Line, Tile},
    *,
};
use ttf_parser::Face;

const NS: &str = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;
const GROUP: &str = r#"<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>"#;
const COLORS: &str = r#"<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>"#;
const EMU: f32 = 12_700.;

fn rels() -> String {
    String::from(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    )
}
fn link(s: &mut String, id: usize, kind: &str, target: &str) -> Result<()> {
    write!(
        s,
        r#"<Relationship Id="rId{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/>"#
    )?;
    Ok(())
}
fn links(zip: &mut Archive, name: &str, mut s: String) -> Result<()> {
    s.push_str("</Relationships>");
    add(zip, name, s.as_bytes(), false)
}
fn theme() -> String {
    let mut s = String::from(
        r#"<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="PDF"><a:themeElements><a:clrScheme name="PDF">"#,
    );
    for (name, color) in [
        ("dk1", "000000"),
        ("lt1", "FFFFFF"),
        ("dk2", "203449"),
        ("lt2", "E6EDF7"),
        ("accent1", "1565C0"),
        ("accent2", "D45E18"),
        ("accent3", "27765C"),
        ("accent4", "7647AB"),
        ("accent5", "1491AE"),
        ("accent6", "B69828"),
        ("hlink", "0062C4"),
        ("folHlink", "714C99"),
    ] {
        write!(s, r#"<a:{name}><a:srgbClr val="{color}"/></a:{name}>"#).unwrap();
    }
    s.push_str(r#"</a:clrScheme><a:fontScheme name="PDF">"#);
    for name in ["majorFont", "minorFont"] {
        write!(s,r#"<a:{name}><a:latin typeface="Arial"/><a:ea typeface="Meiryo"/><a:cs typeface="Arial"/><a:font script="Jpan" typeface="Meiryo"/></a:{name}>"#).unwrap();
    }
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#.repeat(3);
    let line = r#"<a:ln w="12700"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:prstDash val="solid"/></a:ln>"#.repeat(3);
    let effect = r#"<a:effectStyle><a:effectLst/></a:effectStyle>"#.repeat(3);
    write!(s,r#"</a:fontScheme><a:fmtScheme name="PDF"><a:fillStyleLst>{fill}</a:fillStyleLst><a:lnStyleLst>{line}</a:lnStyleLst><a:effectStyleLst>{effect}</a:effectStyleLst><a:bgFillStyleLst>{fill}</a:bgFillStyleLst></a:fmtScheme></a:themeElements></a:theme>"#).unwrap();
    s
}

fn start(zip: &mut Archive, count: usize, size: [f32; 2]) -> Result<()> {
    let [cx, cy] = size.map(emu);
    let mut types = String::from(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Default Extension="png" ContentType="image/png"/><Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>"#,
    );
    for (path, kind) in [
        ("presentation", "presentation.main"),
        ("slideMasters/slideMaster1", "slideMaster"),
        ("slideLayouts/slideLayout1", "slideLayout"),
    ] {
        write!(
            types,
            r#"<Override PartName="/ppt/{path}.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.{kind}+xml"/>"#
        )?;
    }
    let mut root = rels();
    link(&mut root, 1, "officeDocument", "ppt/presentation.xml")?;
    links(zip, "_rels/.rels", root)?;
    let mut prs = format!(
        r#"<p:presentation {NS} autoCompressPictures="0"><p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst><p:sldIdLst>"#
    );
    let mut table = rels();
    link(
        &mut table,
        1,
        "slideMaster",
        "slideMasters/slideMaster1.xml",
    )?;
    for i in 1..=count {
        let path = format!("slides/slide{i}.xml");
        write!(
            types,
            r#"<Override PartName="/ppt/{path}" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slide+xml"/>"#
        )?;
        link(&mut table, i + 1, "slide", &path)?;
        write!(prs, r#"<p:sldId id="{}" r:id="rId{}"/>"#, 255 + i, i + 1)?;
    }
    types.push_str("</Types>");
    write!(
        prs,
        r#"</p:sldIdLst><p:sldSz cx="{cx}" cy="{cy}" type="custom"/><p:notesSz cx="6858000" cy="9144000"/></p:presentation>"#
    )?;
    add(zip, "[Content_Types].xml", types.as_bytes(), false)?;
    add(zip, "ppt/presentation.xml", prs.as_bytes(), false)?;
    links(zip, "ppt/_rels/presentation.xml.rels", table)?;
    let master = format!(
        r#"<p:sldMaster {NS}><p:cSld>{GROUP}</p:spTree></p:cSld><p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst></p:sldMaster>"#
    );
    add(
        zip,
        "ppt/slideMasters/slideMaster1.xml",
        master.as_bytes(),
        false,
    )?;
    let mut table = rels();
    link(
        &mut table,
        1,
        "slideLayout",
        "../slideLayouts/slideLayout1.xml",
    )?;
    link(&mut table, 2, "theme", "../theme/theme1.xml")?;
    links(zip, "ppt/slideMasters/_rels/slideMaster1.xml.rels", table)?;
    let layout = format!(
        r#"<p:sldLayout {NS} type="blank" preserve="1"><p:cSld name="白紙">{GROUP}</p:spTree></p:cSld>{COLORS}</p:sldLayout>"#
    );
    add(
        zip,
        "ppt/slideLayouts/slideLayout1.xml",
        layout.as_bytes(),
        false,
    )?;
    let mut table = rels();
    link(
        &mut table,
        1,
        "slideMaster",
        "../slideMasters/slideMaster1.xml",
    )?;
    links(zip, "ppt/slideLayouts/_rels/slideLayout1.xml.rels", table)?;
    add(zip, "ppt/theme/theme1.xml", theme().as_bytes(), false)
}

fn emu(pt: f32) -> i64 {
    (pt * EMU).round() as i64
}
fn slide_size([w, h]: [f32; 2]) -> [f32; 2] {
    // One presentation has one slide size. Use the first selected page,
    // within PowerPoint's 1..56 inch limits. Never stretch another page.
    let k = (4032. / w.max(h)).min((72. / w.min(h)).max(1.));
    [(w * k).clamp(72., 4032.), (h * k).clamp(72., 4032.)]
}

#[derive(Clone, Copy)]
struct Frame {
    scale: f32,
    dx: f32,
    dy: f32,
    width: f32,
    height: f32,
}
impl Frame {
    fn new([sw, sh]: [f32; 2], [w, h]: [f32; 2]) -> Self {
        let scale = (sw / w).min(sh / h);
        Self {
            scale,
            dx: (sw - w * scale).max(0.) / 2.,
            dy: (sh - h * scale).max(0.) / 2.,
            width: w,
            height: h,
        }
    }
    fn coord(&self, [x, y, w, h]: [f32; 4]) -> [i64; 4] {
        let (x, y) = (self.dx + x * self.scale, self.dy + y * self.scale);
        let (l, t) = (emu(x), emu(y));
        [
            l,
            t,
            (emu(x + w * self.scale) - l).max(1),
            (emu(y + h * self.scale) - t).max(1),
        ]
    }
    fn picture(&self, t: &Tile, [gw, gh]: [usize; 2]) -> [i64; 4] {
        let [x, y, r, b] = t.rect;
        let (sx, sy) = (self.width / gw as f32, self.height / gh as f32);
        self.coord([
            x as f32 * sx,
            y as f32 * sy,
            (r - x) as f32 * sx,
            (b - y) as f32 * sy,
        ])
    }
}

fn geometry(s: &mut String, [x, y, cx, cy]: [i64; 4]) -> Result<()> {
    write!(
        s,
        r#"<p:spPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:noFill/><a:ln><a:noFill/></a:ln></p:spPr>"#
    )?;
    Ok(())
}

// Japanese body copy is set in Meiryo (full-width kana and kanji). Measure
// proportional Latin runs in the chosen substitute face where available.
// No source or system font data is embedded in the presentation.
struct Metrics<'a> {
    latin: [Option<Face<'a>>; 2],
}
impl Metrics<'_> {
    fn advance(&self, c: char, bold: bool) -> f32 {
        if !c.is_ascii() {
            return if ('\u{ff61}'..='\u{ff9f}').contains(&c) {
                0.5
            } else {
                1.
            };
        }
        if let Some(f) = &self.latin[usize::from(bold)]
            && let Some(w) = f.glyph_index(c).and_then(|g| f.glyph_hor_advance(g))
        {
            return w as f32 / f.units_per_em() as f32;
        }
        match c {
            ' ' | '.' | ',' | ':' | 'i' | 'l' | 'I' => 0.28,
            'W' | 'M' | 'w' | 'm' => 0.84,
            'A'..='Z' => 0.68,
            _ => 0.55,
        }
    }
    fn fit(&self, line: &Line, native: bool) -> ([f32; 4], f32, f32) {
        let [l, t, r, b] = line.bounds;
        let mut last = 0.;
        let mut width = 0.;
        let mut count = 0usize;
        for (part, weight) in line.spans() {
            for c in part.chars() {
                width += last;
                last = self.advance(c, weight);
                count += 1;
            }
        }
        let gaps = count.saturating_sub(1);
        if !native {
            let em = (b - t).min((r - l) / (width + last)).max(0.1);
            return ([l, t, r - l, b - t], em, 0.);
        }
        // Preserve the original baseline and character origins. Adjust
        // tracking first, and reduce type size only for condensed fonts.
        let mut em = line.em;
        let mut space = 0.;
        if gaps > 0 && width > 0. {
            let fitted = line.advance / width;
            em = em.min(fitted * 1.08).max(em * 0.55);
            space = ((line.advance - width * em) / gaps as f32).clamp(-em * 0.18, em * 0.45);
        }
        let [ox, oy] = line.origin;
        let x = if (ox - l).abs() <= em { ox.max(0.) } else { l };
        let w = (line.advance + last * em).max(r - x);
        let h = em * 1.18;
        // PowerPoint centers the font's line box, not its ink. Meiryo's
        // Japanese baseline is higher within that box than Arial's.
        let baseline = if line.text.is_ascii() { 0.38 } else { 0.285 };
        let y = oy - em * baseline - h * 0.5;
        ([x, y, w, h], em, space)
    }
}

fn type_shape(
    s: &mut String,
    frame: Frame,
    lines: &[&Line],
    id: usize,
    metrics: &Metrics,
) -> Result<()> {
    let line = lines[0];
    let native = matches!(line.ink, Ink::Editable);
    let (mut rect, _, _) = metrics.fit(line, native);
    for next in &lines[1..] {
        let (r, _, _) = metrics.fit(next, true);
        rect[2] = rect[2].max(r[0] + r[2] - rect[0]);
        rect[3] = rect[3].max(r[1] + r[3] - rect[1]);
    }
    rect[0] = rect[0].clamp(0., frame.width);
    rect[1] = rect[1].clamp(0., frame.height);
    rect[2] = rect[2].min(frame.width - rect[0]);
    rect[3] = rect[3].min(frame.height - rect[1]);
    let alpha = if native { "" } else { r#"<a:alpha val="0"/>"# };
    let kind = if native {
        "本文"
    } else if line.ocr {
        "OCR"
    } else {
        "検索用文字"
    };

    write!(
        s,
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{kind} {id}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>"#
    )?;
    geometry(s, frame.coord(rect))?;
    s.push_str(r#"<p:txBody><a:bodyPr wrap="none" lIns="0" tIns="0" rIns="0" bIns="0" anchor="ctr"><a:noAutofit/></a:bodyPr><a:lstStyle/>"#);
    for line in lines {
        let [r, g, b] = line.rgb;
        let (_, em, space) = metrics.fit(line, native);
        let sz = (em * frame.scale * 100.).round().clamp(100., 400_000.) as i32;
        let spc = (space * frame.scale * 100.)
            .round()
            .clamp(-400_000., 400_000.) as i32;
        let spacing = if lines.len() > 1 {
            let pt = ((lines[1].origin[1] - lines[0].origin[1]) * frame.scale * 100.)
                .round()
                .max(1.) as i64;
            format!(r#"<a:spcPts val="{pt}"/>"#)
        } else {
            r#"<a:spcPct val="100000"/>"#.to_owned()
        };
        write!(
            s,
            r#"<a:p><a:pPr marL="0" marR="0" indent="0" algn="l" fontAlgn="base"><a:lnSpc>{spacing}</a:lnSpc><a:spcBef><a:spcPts val="0"/></a:spcBef><a:spcAft><a:spcPts val="0"/></a:spcAft><a:buNone/></a:pPr>"#
        )?;
        for (part, weight) in line.spans() {
            let bold = u8::from(weight);
            let content = escape(part);
            write!(
                s,
                r#"<a:r><a:rPr lang="ja-JP" altLang="en-US" sz="{sz}" b="{bold}" spc="{spc}" kern="400000" dirty="0"><a:solidFill><a:srgbClr val="{r:02X}{g:02X}{b:02X}">{alpha}</a:srgbClr></a:solidFill><a:latin typeface="Arial"/><a:ea typeface="Meiryo"/><a:cs typeface="Arial"/></a:rPr><a:t>{content}</a:t></a:r>"#
            )?;
        }
        s.push_str("</a:p>");
    }
    s.push_str("</p:txBody></p:sp>");
    Ok(())
}

// Identity child coordinates keep all native shapes on the original slide grid.
fn group(
    s: &mut String,
    id: &mut usize,
    name: &str,
    mut rect: [i64; 4],
    lines: &[&Line],
    frame: Frame,
    metrics: &Metrics,
) -> Result<()> {
    for line in lines {
        let [x, y, w, h] = frame.coord(metrics.fit(line, true).0);
        let r = (rect[0] + rect[2]).max(x + w);
        let b = (rect[1] + rect[3]).max(y + h);
        rect[0] = rect[0].min(x);
        rect[1] = rect[1].min(y);
        rect[2] = r - rect[0];
        rect[3] = b - rect[1];
    }
    let [x, y, w, h] = rect;
    *id += 1;
    let label = escape(name);
    write!(
        s,
        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="{label}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/><a:chOff x="{x}" y="{y}"/><a:chExt cx="{w}" cy="{h}"/></a:xfrm></p:grpSpPr>"#
    )?;
    Ok(())
}

fn paragraph<'a>(page: &'a LayoutPage, used: &mut [bool], first: usize) -> Vec<&'a Line> {
    let line = &page.lines[first];
    used[first] = true;
    let mut result = vec![line];
    if page.panels == 0 || !matches!(line.ink, Ink::Editable) {
        return result;
    }
    let mut step = None;
    for (i, next) in page.lines.iter().enumerate().skip(first + 1).take(128) {
        let dy = next.origin[1] - result.last().unwrap().origin[1];
        if dy > line.em * 1.65 {
            break;
        }
        if used[i]
            || dy < line.em * 0.75
            || !matches!(next.ink, Ink::Editable)
            || (line.origin[0] - next.origin[0]).abs() > line.em * 0.35
            || (line.em - next.em).abs() > 0.4
            || line.rgb != next.rgb
            || step.is_some_and(|d: f32| (d - dy).abs() > 0.8)
        {
            continue;
        }
        result.push(next);
        used[i] = true;
        step = Some(dy);
        if result.len() == 12 {
            break;
        }
    }
    result
}

fn slide(
    zip: &mut Archive,
    index: usize,
    size: [f32; 2],
    page: &LayoutPage,
    layers: Layers,
    metrics: &Metrics,
) -> Result<()> {
    let frame = Frame::new(size, page.points);
    let n = page.number;
    let mut table = rels();
    link(
        &mut table,
        1,
        "slideLayout",
        "../slideLayouts/slideLayout1.xml",
    )?;
    let mut s = format!(r#"<p:sld {NS}><p:cSld name="原稿 {n} ページ">"#);
    let mut id = 1;
    let mut used = vec![false; page.lines.len()];
    for &i in page.labels.iter().flatten() {
        used[i] = true
    }
    for (j, tile) in std::iter::once(&page.background)
        .chain(&page.figures)
        .enumerate()
    {
        let path = format!("media/page{index}-{j}.png");
        add(zip, &format!("ppt/{path}"), &tile.png, true)?;
        let rid = j + 2;
        link(&mut table, rid, "image", &format!("../{path}"))?;
        let fill = format!(r#"<a:blip r:embed="rId{rid}"/><a:stretch><a:fillRect/></a:stretch>"#);
        if j == 0 {
            if frame.dx < 0.001 && frame.dy < 0.001 {
                write!(
                    s,
                    r#"<p:bg><p:bgPr><a:blipFill dpi="0" rotWithShape="1">{fill}</a:blipFill><a:effectLst/></p:bgPr></p:bg>{GROUP}"#
                )?;
                continue;
            }
            s.push_str(GROUP);
        }
        let rect = frame.picture(tile, page.grid);
        let labels: Vec<_> = j
            .checked_sub(1)
            .and_then(|i| page.labels.get(i))
            .into_iter()
            .flatten()
            .map(|&i| &page.lines[i])
            .collect();
        let mut caption = Vec::new();
        let mut heading = None;
        if j > page.panels
            && let Some(&(i, k)) = page.badges.get(j - page.panels - 1)
        {
            let title = &page.lines[i];
            used[i] = true;
            heading = Some(title);
            caption = paragraph(page, &mut used, k);
            let mut content = caption.clone();
            content.push(title);
            group(&mut s, &mut id, &title.text, rect, &content, frame, metrics)?;
        }
        if j > 0 && j <= page.panels {
            let [x, _, r, b] = tile.rect;
            let l = x as f32 * page.points[0] / page.grid[0] as f32;
            let right = r as f32 * page.points[0] / page.grid[0] as f32;
            let bottom = b as f32 * page.points[1] / page.grid[1] as f32;
            if let Some((i, line)) = page.lines.iter().enumerate().find(|(i, t)| {
                !used[*i]
                    && matches!(t.ink, Ink::Editable)
                    && t.text
                        .chars()
                        .filter(|c| c.is_alphanumeric())
                        .take(2)
                        .count()
                        == 2
                    && t.bounds[0] >= l - 5.
                    && t.bounds[2] <= right + 5.
                    && t.bounds[1] >= bottom - 1.
                    && t.bounds[1] - bottom < t.em * 1.6
            }) {
                caption = paragraph(page, &mut used, i);
                let title: String = line.text.chars().take(25).collect();
                let mut members = caption.clone();
                members.extend_from_slice(&labels);
                group(
                    &mut s,
                    &mut id,
                    &format!("図 {j:02} ｜ {title}"),
                    rect,
                    &members,
                    frame,
                    metrics,
                )?;
            }
        }
        id += 1;
        if caption.is_empty() && !labels.is_empty() {
            group(
                &mut s,
                &mut id,
                &format!("図 {j} ・注記"),
                rect,
                &labels,
                frame,
                metrics,
            )?;
            id += 1;
        }
        let name = if j == 0 {
            format!("原稿 {n} ページ 背景")
        } else {
            format!("図 {j}")
        };
        write!(
            s,
            r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="{name}"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill>{fill}</p:blipFill>"#
        )?;
        geometry(&mut s, frame.picture(tile, page.grid))?;
        s.push_str("</p:pic>");
        for &label in &labels {
            id += 1;
            type_shape(&mut s, frame, &[label], id, metrics)?;
        }
        if let Some(title) = heading {
            id += 1;
            type_shape(&mut s, frame, &[title], id, metrics)?;
        }
        if !caption.is_empty() {
            id += 1;
            type_shape(&mut s, frame, &caption, id, metrics)?;
        }
        if !caption.is_empty() || !labels.is_empty() {
            s.push_str("</p:grpSp>");
        }
    }
    for (i, line) in page.lines.iter().enumerate() {
        if used[i] {
            continue;
        }
        // Picture labels have already been emitted inside their groups.
        if matches!(line.ink, Ink::Editable) || line.ocr || layers == Layers::Facsimile {
            id += 1;
            let block = paragraph(page, &mut used, i);
            type_shape(&mut s, frame, &block, id, metrics)?;
        }
    }
    write!(s, "</p:spTree></p:cSld>{COLORS}</p:sld>")?;
    add(
        zip,
        &format!("ppt/slides/slide{index}.xml"),
        s.as_bytes(),
        false,
    )?;
    links(
        zip,
        &format!("ppt/slides/_rels/slide{index}.xml.rels"),
        table,
    )
}

pub(super) fn presentation(
    doc: &Document,
    pages: &[usize],
    dpi: u64,
    q: &Value,
) -> Result<(Value, Vec<u8>)> {
    let layers = if q["layout"] == "faithful" {
        Layers::Facsimile
    } else {
        Layers::Editable
    };
    let fonts = std::env::var_os("WINDIR").map(|dir| std::path::PathBuf::from(dir).join("Fonts"));
    let data = ["arial.ttf", "arialbd.ttf"].map(|name| {
        fonts
            .as_ref()
            .and_then(|p| std::fs::read(p.join(name)).ok())
    });
    let metrics = Metrics {
        latin: data
            .each_ref()
            .map(|blob| blob.as_ref().and_then(|data| Face::parse(data, 0).ok())),
    };
    let mut zip = Archive::new(Cursor::new(Vec::new()));
    let mut budget = LayoutBudget::default();
    let size = slide_size(doc.points(pages[0])?);
    start(&mut zip, pages.len(), size)?;
    for (i, &n) in pages.iter().enumerate() {
        let page = budget.extract(doc, n, dpi, &q["recognized"][n.to_string()], layers)?;
        slide(&mut zip, i + 1, size, &page, layers, &metrics)?;
    }
    let data = zip.finish()?.into_inner();
    ensure!(
        data.len() < LIMIT,
        "PowerPoint のデータが大きすぎます。ページを分けてください。"
    );
    Ok((budget.report(), data))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fit_mixed_orientation() {
        let s = slide_size([595., 842.]);
        assert_eq!(s, [595., 842.]);
        let f = Frame::new(s, [842., 595.]);
        let [x, y, w, h] = f.coord([0., 0., 842., 595.]);
        assert_eq!(x, 0);
        assert!((w - emu(595.)).abs() <= 1 && (h + 2 * y - emu(842.)).abs() <= 2);
        assert!((w as f32 / h as f32 - 842. / 595.).abs() < 0.0001);
        assert_eq!(slide_size([20000., 10000.]), [4032., 2016.]);
    }
    #[test]
    fn allowed_layout_options() {
        for (fmt, layout, allowed) in [
            ("html", "preserve", true),
            ("html", "faithful", false),
            ("pptx", "preserve", true),
            ("pptx", "faithful", true),
            ("pptx", "flow", false),
            ("docx", "preserve", false),
        ] {
            let q = json!({"format":fmt,"layout":layout});
            assert_eq!(extension("export", &q).is_ok(), allowed);
        }
        assert!(extension("export", &json!({"format":"pptx","images":"figures"})).is_err());
    }
}
