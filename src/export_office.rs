//! Minimal Open XML packages. Only literal text and internally referenced
//! PNGs, with no macros, formulas, remote content or external relationships.
use super::*;
use images::Picture;
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const DOC: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const SHEET: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const DRAW: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const WP: &str = "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing";
const PIC: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";
const XDR: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";

pub(super) fn office(pages: &[PageText], excel: bool) -> Result<Vec<u8>> {
    let mut zip = Archive::new(Cursor::new(Vec::new()));
    let artwork = pages.iter().any(|p| !p.pictures.is_empty());
    let (main, mime) = if excel {
        ("xl/workbook.xml", "spreadsheetml.sheet")
    } else {
        ("word/document.xml", "wordprocessingml.document")
    };
    let mut types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/{main}" ContentType="application/vnd.openxmlformats-officedocument.{mime}.main+xml"/>"#
    );
    if artwork {
        types.push_str(r#"<Default Extension="png" ContentType="image/png"/>"#)
    }
    if excel {
        for n in 1..=if artwork { 2 } else { 1 } {
            write!(
                types,
                r#"<Override PartName="/xl/worksheets/sheet{n}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#
            )?;
        }
        if artwork {
            types.push_str(r#"<Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>"#)
        }
    }
    types.push_str("</Types>");
    add(&mut zip, "[Content_Types].xml", types.as_bytes(), false)?;
    add(&mut zip,"_rels/.rels",format!(r#"<Relationships xmlns="{PKG}"><Relationship Id="rId1" Type="{DOC}/officeDocument" Target="{main}"/></Relationships>"#).as_bytes(),false)?;
    if excel {
        let second = if artwork {
            r#"<sheet name="画像" sheetId="2" r:id="rId2"/>"#
        } else {
            ""
        };
        let rel = if artwork {
            r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/>"#
        } else {
            ""
        };
        add(&mut zip,main,format!(r#"<workbook xmlns="{SHEET}" xmlns:r="{DOC}"><sheets><sheet name="本文" sheetId="1" r:id="rId1"/>{second}</sheets></workbook>"#).as_bytes(),false)?;
        add(&mut zip,"xl/_rels/workbook.xml.rels",format!(r#"<Relationships xmlns="{PKG}"><Relationship Id="rId1" Type="{DOC}/worksheet" Target="worksheets/sheet1.xml"/>{rel}</Relationships>"#).as_bytes(),false)?;
        worksheet(&mut zip, pages)?;
        if artwork {
            picture_sheet(&mut zip, pages)?;
        }
    } else {
        document(&mut zip, pages)?;
    }
    if artwork {
        let (base, relpath, target) = if excel {
            ("xl", "xl/drawings/_rels/drawing1.xml.rels", "../media")
        } else {
            ("word", "word/_rels/document.xml.rels", "media")
        };
        let mut rels = format!(r#"<Relationships xmlns="{PKG}">"#);
        for (i, pic) in pages.iter().flat_map(|p| &p.pictures).enumerate() {
            let id = i + 1;
            let name = &pic.name;
            add(&mut zip, &format!("{base}/media/{name}"), &pic.data, true)?;
            write!(
                rels,
                r#"<Relationship Id="rId{id}" Type="{DOC}/image" Target="{target}/{name}"/>"#
            )?;
        }
        rels.push_str("</Relationships>");
        add(&mut zip, relpath, rels.as_bytes(), false)?;
    }
    Ok(zip.finish()?.into_inner())
}

fn worksheet(zip: &mut Archive, pages: &[PageText]) -> Result<()> {
    let mut body = format!(
        r#"<worksheet xmlns="{SHEET}"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols><col min="1" max="2" width="11" customWidth="1"/><col min="3" max="3" width="95" customWidth="1"/></cols><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>ページ</t></is></c><c r="B1" t="inlineStr"><is><t>行</t></is></c><c r="C1" t="inlineStr"><is><t>本文</t></is></c></row>"#
    );
    let mut row = 1;
    for PageText { page, text, .. } in pages {
        for (i, line) in text.lines().enumerate() {
            row += 1;
            ensure!(
                row <= 1_048_576 && line.encode_utf16().count() <= 32_767,
                "Excelの行数またはセルの上限を超えています。"
            );
            write!(
                body,
                r#"<row r="{row}"><c r="A{row}"><v>{page}</v></c><c r="B{row}"><v>{}</v></c><c r="C{row}" t="inlineStr"><is><t xml:space="preserve">{}</t></is></c></row>"#,
                i + 1,
                escape(line)
            )?;
            ensure!(body.len() <= LIMIT, "ページ範囲を分けてください。");
        }
    }
    write!(
        body,
        r#"</sheetData><autoFilter ref="A1:C{row}"/></worksheet>"#
    )?;
    add(zip, "xl/worksheets/sheet1.xml", body.as_bytes(), false)?;
    Ok(())
}

fn picture(body: &mut String, p: &Picture, id: usize, excel: bool) -> Result<()> {
    let prefix = if excel { "xdr" } else { "pic" };
    let (cx, cy) = p.fit(excel);
    let label = &p.label;
    let name = &p.name;
    write!(
        body,
        r#"<{prefix}:pic><{prefix}:nvPicPr><{prefix}:cNvPr id="{id}" name="{name}" descr="{label}"/><{prefix}:cNvPicPr><a:picLocks noChangeAspect="1"/></{prefix}:cNvPicPr></{prefix}:nvPicPr><{prefix}:blipFill><a:blip r:embed="rId{id}"/><a:stretch><a:fillRect/></a:stretch></{prefix}:blipFill><{prefix}:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></{prefix}:spPr></{prefix}:pic>"#
    )?;
    Ok(())
}

fn picture_sheet(zip: &mut Archive, pages: &[PageText]) -> Result<()> {
    let mut sheet = format!(
        r#"<worksheet xmlns="{SHEET}" xmlns:r="{DOC}"><sheetViews><sheetView workbookViewId="0"><pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/></sheetView></sheetViews><cols><col min="1" max="2" width="12" customWidth="1"/><col min="3" max="3" width="95" customWidth="1"/></cols><sheetData><row r="1"><c r="A1" t="inlineStr"><is><t>ページ</t></is></c><c r="B1" t="inlineStr"><is><t>番号</t></is></c><c r="C1" t="inlineStr"><is><t>画像</t></is></c></row>"#
    );
    let mut drawing = format!(r#"<xdr:wsDr xmlns:xdr="{XDR}" xmlns:a="{DRAW}" xmlns:r="{DOC}">"#);
    let mut id = 0;
    for PageText { page, pictures, .. } in pages {
        for (i, p) in pictures.iter().enumerate() {
            id += 1;
            let row = id + 1;
            let index = i + 1;
            let (cx, cy) = p.fit(true);
            let height = cy.div_ceil(12700) + 10;
            write!(
                sheet,
                r#"<row r="{row}" ht="{height}" customHeight="1"><c r="A{row}"><v>{page}</v></c><c r="B{row}"><v>{index}</v></c></row>"#
            )?;
            write!(
                drawing,
                r#"<xdr:oneCellAnchor><xdr:from><xdr:col>2</xdr:col><xdr:colOff>50800</xdr:colOff><xdr:row>{id}</xdr:row><xdr:rowOff>50800</xdr:rowOff></xdr:from><xdr:ext cx="{cx}" cy="{cy}"/>"#
            )?;
            picture(&mut drawing, p, id, true)?;
            drawing.push_str("<xdr:clientData/></xdr:oneCellAnchor>");
        }
    }
    sheet.push_str(r#"</sheetData><drawing r:id="rId1"/></worksheet>"#);
    drawing.push_str("</xdr:wsDr>");
    add(zip, "xl/worksheets/sheet2.xml", sheet.as_bytes(), false)?;
    add(zip, "xl/drawings/drawing1.xml", drawing.as_bytes(), false)?;
    add(zip,"xl/worksheets/_rels/sheet2.xml.rels",format!(r#"<Relationships xmlns="{PKG}"><Relationship Id="rId1" Type="{DOC}/drawing" Target="../drawings/drawing1.xml"/></Relationships>"#).as_bytes(),false)?;
    Ok(())
}

fn document(zip: &mut Archive, pages: &[PageText]) -> Result<()> {
    let mut body = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="{DOC}" xmlns:wp="{WP}" xmlns:a="{DRAW}" xmlns:pic="{PIC}"><w:body>"#
    );
    let mut id = 0;
    for (i, p) in pages.iter().enumerate() {
        if i != 0 {
            body.push_str(r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#)
        }
        for line in p.text.lines() {
            write!(
                body,
                r#"<w:p><w:pPr><w:spacing w:after="40"/></w:pPr><w:r><w:rPr><w:rFonts w:ascii="Calibri" w:eastAsia="Yu Gothic"/><w:sz w:val="21"/></w:rPr><w:t xml:space="preserve">{}</w:t></w:r></w:p>"#,
                escape(line)
            )?;
            ensure!(body.len() <= LIMIT, "ページ範囲を分けてください。");
        }
        for pic in &p.pictures {
            id += 1;
            let (cx, cy) = pic.fit(false);
            let name = &pic.name;
            let label = &pic.label;
            write!(
                body,
                r#"<w:p><w:pPr><w:spacing w:before="80" w:after="120"/><w:jc w:val="center"/></w:pPr><w:r><w:drawing><wp:inline distT="0" distB="0" distL="0" distR="0"><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{id}" name="{name}" descr="{label}"/><wp:cNvGraphicFramePr><a:graphicFrameLocks noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic><a:graphicData uri="{PIC}">"#
            )?;
            picture(&mut body, pic, id, false)?;
            body.push_str("</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p>");
        }
    }
    body.push_str(r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1134" w:right="1134" w:bottom="1134" w:left="1134" w:header="567" w:footer="567" w:gutter="0"/></w:sectPr></w:body></w:document>"#);
    add(zip, "word/document.xml", body.as_bytes(), false)?;
    Ok(())
}
