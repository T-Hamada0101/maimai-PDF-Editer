//! In-memory PDF fixtures. Two levels of reusable Form XObjects, a solid
//! red image and independently painted paths let us check pixels as well
//! as bounding rectangles. No desktop, clipboard or external PDF required.
use super::*;

fn fixture(props: &str, page: &str, form: &str, inner: &str, matrix: &str) -> Result<Document> {
    fn stream(params: &str, s: &str) -> String {
        format!("<< {params} /Length {} >>\nstream\n{s}\nendstream", s.len())
    }
    let text = "/Font << /T << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> \
                /ExtGState << /Clear << /ca 0 /CA 0 >> /Stroke << /ca 0 /CA 1 >> >>";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 400] {props} /Resources << {text} /XObject << /F 5 0 R /Im 6 0 R >> >> /Contents 4 0 R >>"
        ),
        stream("", page),
        stream(
            &format!(
                "/Type /XObject /Subtype /Form /BBox [0 0 120 140] /Resources << {text} /XObject << /Im 6 0 R /G 7 0 R >> >>"
            ),
            form,
        ),
        stream(
            "/Type /XObject /Subtype /Image /Width 40 /Height 40 /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /ASCIIHexDecode",
            &("FF0000".repeat(40 * 40) + ">"),
        ),
        stream(
            &format!(
                "/Type /XObject /Subtype /Form /BBox [0 0 110 120] {matrix} /Resources << /XObject << /Im 6 0 R >> >>"
            ),
            inner,
        ),
    ];
    let mut data = String::from("%PDF-1.7\n");
    let mut offsets = String::from("xref\n0 8\n0000000000 65535 f \n");
    for (i, obj) in objects.iter().enumerate() {
        writeln!(offsets, "{:010} 00000 n ", data.len())?;
        writeln!(data, "{} 0 obj\n{obj}\nendobj", i + 1)?;
    }
    let pos = data.len();
    write!(
        data,
        "{offsets}trailer\n<< /Size 8 /Root 1 0 R >>\nstartxref\n{pos}\n%%EOF\n"
    )?;
    Document::from_bytes(data.into_bytes())
}
fn same(actual: BoxPt, expected: BoxPt) {
    for (v, want) in actual.into_iter().zip(expected) {
        assert!(
            (v - want).abs() < 0.012,
            "got {actual:?}, expected {expected:?}"
        );
    }
}
fn change(doc: &Document, id: i32, action: &str, bbox: BoxPt) -> Result<Document> {
    let draft = Document::from_shared(doc.snapshot())?;
    let bytes = draft.image(
        ImageEdit {
            page: 1,
            action: action.to_owned(),
            id: Some(id),
            bbox,
            visible_only: true,
        },
        vec![],
    )?;
    Document::from_bytes(bytes)
}
#[test]
fn ocr_review_distinguishes_painted_text_without_changing_coverage() -> Result<()> {
    let doc = fixture(
        "",
        "q BT /T 18 Tf 10 360 Td (A) Tj ET Q
         q BT /T 18 Tf 3 Tr 10 320 Td (B) Tj ET Q
         q /Clear gs BT /T 18 Tf 10 280 Td (C) Tj ET Q
         q /Stroke gs BT /T 18 Tf 1 Tr 10 240 Td (D) Tj ET Q
         q /Stroke gs BT /T 18 Tf 2 Tr 10 200 Td (E) Tj ET Q
         q /Clear gs BT /T 18 Tf 2 Tr 10 160 Td (F) Tj ET Q
         q /F Do Q",
        "BT /T 18 Tf 10 90 Td (G) Tj ET",
        "",
        "",
    )?;
    let review = doc.review_areas(1)?;
    let save = doc.searchable_areas(1)?;
    assert_eq!(review.len(), save.len());
    for (a, b) in review.iter().zip(save) {
        assert_eq!(a.bbox, b.bbox);
        assert_eq!(a.glyph, b.glyph);
        assert!(b.paint.is_none());
    }
    for (ch, expected) in "ABCDEFG"
        .chars()
        .zip([true, false, false, true, true, false, true])
    {
        let area = review
            .iter()
            .find(|a| a.glyph.is_some_and(|(c, _)| c == ch))
            .unwrap();
        let paint = if expected {
            TextPaint::Visible
        } else {
            TextPaint::Invisible
        };
        assert_eq!(area.paint, Some(paint), "{ch}");
    }
    Ok(())
}

#[test]
fn clipped_picture_inside_translated_form_uses_visible_coordinates() -> Result<()> {
    // Export omits the background. The editor keeps both placements.
    let doc = fixture(
        "",
        "q 300 0 0 400 0 0 cm /Im Do Q q 1 0 0 1 24 34 cm /F Do Q",
        "q 20 10 80 70 re W n 100 0 0 100 0 0 cm /Im Do Q",
        "",
        "",
    )?;
    let result = doc.figure_boxes(1)?;
    assert_eq!(result.len(), 1);
    same(result[0], [44., 286., 124., 356.]);
    let images = doc.image_boxes(1)?;
    assert_eq!(images.len(), 2);
    assert_eq!(images[0].id, 0);
    assert!(!images[1].grouped);
    same(images[1].bbox, [24., 266., 124., 366.]);
    same(images[1].visible.unwrap(), result[0]);
    let copy = doc.copy_image(1, images[1].id)?;
    assert_eq!((copy.width, copy.height), (32, 28));
    Ok(())
}
#[test]
fn repeated_form_isolated_copy_does_not_touch_siblings() -> Result<()> {
    // Both the nested form and page paint a blue rectangle on top of red.
    let doc = fixture(
        "",
        "q 1 0 0 1 10 30 cm /F Do Q q 1 0 0 1 150 30 cm /F Do Q 0 0 1 rg 0 0 300 240 re f",
        "q 1 0 0 1 15 25 cm /G Do Q 0 0 1 rg 0 0 120 140 re f",
        "q 40 0 0 40 8 5 cm /Im Do Q 0 0 1 rg 0 0 70 60 re f",
        "",
    )?;
    let before = doc.raster(1, 400, true)?.pixels;
    let images = doc.image_boxes(1)?;
    assert_eq!(images.len(), 2);
    same(images[0].bbox, [33., 300., 73., 340.]);
    same(images[1].bbox, [173., 300., 213., 340.]);
    assert_ne!(images[0].id, images[1].id);
    for image in images {
        assert!(image.id < 0 && image.grouped);
        assert!(change(&doc, image.id, "delete", [0.; 4]).is_err());
        assert!(change(&doc, image.id, "move", [1., 1., 20., 20.]).is_err());
        let copy = doc.copy_image(1, image.id)?;
        assert_eq!((copy.width, copy.height), (40, 40));
        let red = copy
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|px| px[2] > 240 && px[1] < 10 && px[0] < 10)
            .count();
        assert!(red > 1500, "sibling leaked: {red} red pixels");
    }
    assert!(doc.copy_image(1, -9999).is_err());
    assert!(doc.copy_image(1, 0).is_err()); // form index is not an image ID
    assert_eq!(doc.raster(1, 400, true)?.pixels, before);
    Ok(())
}
#[test]
fn crop_rotation_and_inner_form_matrix() -> Result<()> {
    let doc = fixture(
        "/CropBox [10 20 270 330] /Rotate 90",
        "q 1 0 0 1 44 60 cm /F Do Q",
        "/G Do",
        "q 40 0 0 20 5 7 cm /Im Do Q",
        "/Matrix [1 0 0 1 8 12]",
    )?;
    let images = doc.image_boxes(1)?;
    assert_eq!(images.len(), 1);
    same(images[0].bbox, [59., 47., 79., 87.]);
    same(images[0].visible.unwrap(), images[0].bbox);
    let raster = doc.raster(1, 310, true)?;
    let idx = ((55 * raster.width + 70) * 4) as usize;
    assert_eq!(&raster.pixels[idx..idx + 3], &[0, 0, 255]);
    Ok(())
}
#[test]
fn an_empty_ancestor_clip_is_not_copyable_or_editable() -> Result<()> {
    let doc = fixture(
        "",
        "q 0 0 40 100 re W n /F Do Q q /F Do Q",
        "q 70 0 30 50 re W n 60 0 0 60 20 0 cm /Im Do Q",
        "",
        "",
    )?;
    let images = doc.image_boxes(1)?;
    assert_eq!(images.len(), 2);
    same(images[0].bbox, images[1].bbox);
    same(images[0].visible.unwrap(), [70., 350., 80., 400.]);
    assert!(images[1].visible.is_none());
    assert!(doc.copy_image(1, images[1].id).is_err());
    assert!(change(&doc, images[1].id, "delete", [0.; 4]).is_err());
    let figures = doc.figure_boxes(1)?;
    assert_eq!(figures.len(), 1);
    same(figures[0], images[0].visible.unwrap());
    Ok(())
}
#[test]
fn single_image_wrapper_edits_only_the_chosen_placement() -> Result<()> {
    let doc = fixture(
        "",
        "q 1 0 0 1 10 30 cm /F Do Q q 1 0 0 1 150 30 cm /F Do Q",
        "/G Do",
        "q 40 0 0 40 8 5 cm /Im Do Q",
        "",
    )?;
    let original = doc.image_boxes(1)?;
    assert_eq!(original.len(), 2);
    assert!(!original[0].grouped);
    let destination = [50., 50., 130., 130.];
    let moved = change(&doc, original[0].id, "move", destination)?;
    let after = moved.image_boxes(1)?;
    assert_eq!(after.len(), 2);
    same(after[0].visible.unwrap(), destination);
    same(after[1].bbox, original[1].bbox);
    let deleted = change(&moved, after[0].id, "delete", [0.; 4])?;
    let last = deleted.image_boxes(1)?;
    assert_eq!(last.len(), 1);
    same(last[0].bbox, original[1].bbox);
    Ok(())
}
#[test]
fn moving_visible_box_preserves_the_direct_image_clip() -> Result<()> {
    let doc = fixture(
        "",
        "q 20 30 50 60 re W n 100 0 0 120 0 0 cm /Im Do Q",
        "",
        "",
        "",
    )?;
    let before = doc.image_boxes(1)?;
    same(before[0].visible.unwrap(), [20., 310., 70., 370.]);
    let moved = change(&doc, 0, "move", [70., 150., 170., 270.])?;
    let after = moved.image_boxes(1)?;
    same(after[0].bbox, [30., 90., 230., 330.]);
    same(after[0].visible.unwrap(), [70., 150., 170., 270.]);
    Ok(())
}

#[test]
fn inspector_preserves_form_depth_paint_order_and_hidden_instances() -> Result<()> {
    let doc = fixture(
        "",
        "q 1 0 0 1 10 30 cm /F Do Q q 1 0 0 1 -210 30 cm /F Do Q",
        "q 1 0 0 1 15 25 cm /G Do Q",
        "q 0 0 32 45 re W n 40 0 0 40 8 5 cm /Im Do Q 0 0 1 rg 0 0 70 60 re f",
        "",
    )?;
    let objects = doc.object_boxes(1)?;
    assert_eq!(objects.len(), 8);
    assert_eq!(doc.visible_object_count(1)?, 4);
    for group in objects.as_chunks::<4>().0 {
        let tree = group.iter().map(|o| (o.kind, o.depth)).collect::<Vec<_>>();
        assert_eq!(tree, [("form", 0), ("form", 1), ("image", 2), ("path", 2)]);
    }
    same(objects[2].bbox, [33., 300., 73., 340.]);
    same(objects[2].visible.unwrap(), [33., 300., 57., 340.]);
    assert!(objects[4..].iter().all(|o| o.visible.is_none()));
    assert_eq!(doc.image_boxes(1)?.len(), 1);
    Ok(())
}

#[test]
fn region_copy_preserves_composite_and_rejects_outside_pixels() -> Result<()> {
    let mut doc = fixture(
        "",
        "q 120 0 0 60 30 70 cm /Im Do Q 0 0 1 rg 90 70 60 60 re f",
        "",
        "",
        "",
    )?;
    let before = doc.raster(1, 400, true)?.pixels;
    let region = [30., 270., 150., 330.];
    let raster = doc.copy_area(1, region)?;
    assert_eq!((raster.width, raster.height), (500, 250));
    let rgb = |col: usize| {
        let offset = 4 * (125 * 500 + col);
        &raster.pixels[offset..offset + 3]
    };
    assert_eq!(rgb(100), [0, 0, 255]);
    assert_eq!(rgb(400), [255, 0, 0]);
    for bad in [
        [-1., 2., 30., 40.],
        [0., 0., 301., 400.],
        [1., 2., 3., 2.],
        [f32::NAN, 2., 30., 40.],
    ] {
        assert!(doc.copy_area(1, bad).is_err());
    }
    assert_eq!(doc.raster(1, 400, true)?.pixels, before);
    doc.protected = true;
    assert!(doc.object_boxes(1).is_err() && doc.figure_boxes(1).is_err());
    assert!(doc.visible_object_count(1).is_err());
    assert!(doc.copy_area(1, region).is_err());
    doc.protected = false;
    doc.extract = false;
    assert!(doc.object_boxes(1).is_err() && doc.copy_area(1, region).is_err());
    assert!(doc.visible_object_count(1).is_err());
    Ok(())
}
