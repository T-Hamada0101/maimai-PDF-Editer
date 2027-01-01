"""Synthetic, local-only inputs and independent saved-PDF checks for ui-smoke.ps1."""
import argparse
from collections import Counter
from contextlib import closing
from io import BytesIO
from pathlib import Path
import shutil
import subprocess

import pypdfium2 as pdfium
from pypdf import PdfReader
from reportlab.lib.utils import ImageReader
from reportlab.pdfbase.pdfmetrics import stringWidth
from reportlab.pdfgen.canvas import Canvas

WIDTH, HEIGHT = 400, 440
CASES = [
    ("1234567890", 3), ("5026680713", 6), ("ABCDEFGHIJ", 3),
    ("RS24356918", 6), ("ABCDEFG", 7), ("23456781", 0),
]


def draw_text(canvas, row, value, hidden=False, before=""):
    if value:
        obj = canvas.beginText(48 + stringWidth(before, "Helvetica", 29), HEIGHT - 62 - 60 * row)
        obj.setTextRenderMode(3 if hidden else 0)
        obj.setFont("Helvetica", 29)
        obj.textOut(value)
        canvas.drawText(obj)


def make_tokens(path):
    buf = BytesIO()
    canvas = Canvas(buf, pagesize=(WIDTH, HEIGHT), invariant=1)
    for i, (value, _) in enumerate(CASES):
        draw_text(canvas, i, value)
    canvas.showPage()
    canvas.save()
    with closing(pdfium.PdfDocument(buf.getvalue())) as doc, closing(doc[0]) as page:
        scan = page.render(scale=4).to_pil().convert("RGB")

    canvas = Canvas(str(path), pagesize=(WIDTH, HEIGHT), invariant=1)
    for position in ("prefix", "visible", "middle", "suffix"):
        hidden = position != "visible"
        if hidden:
            canvas.drawImage(ImageReader(scan), 0, 0, WIDTH, HEIGHT)
        else:
            # Draw just the missing suffix as a raster after the native prefix.
            for i, (value, n) in enumerate(CASES):
                if n == len(value):
                    continue
                x = round((48 + stringWidth(value[:n], "Helvetica", 29)) * 4)
                top = 4 * (24 + 60 * i)
                image = scan.crop((x, top, 4 * WIDTH, top + 4 * 50))
                canvas.drawImage(ImageReader(image), x / 4, HEIGHT - top / 4 - 50, image.width / 4, 50)
        for i, (value, n) in enumerate(CASES):
            offset = {"middle": (len(value) - n) // 2, "suffix": len(value) - n}.get(position, 0)
            draw_text(canvas, i, value[offset:offset + n], hidden, value[:offset])
        canvas.showPage()
    canvas.save()

    # Two separate transparent fragments of 1234567890 with a very small
    # gap instead of the 5. The visible scan is identical to the first page.
    canvas = Canvas(str(path.with_name("narrow.pdf")), pagesize=(WIDTH, HEIGHT), invariant=1)
    canvas.drawImage(ImageReader(scan), 0, 0, WIDTH, HEIGHT)
    width = stringWidth(CASES[0][0], "Helvetica", 29)
    for text, left, right in (("1234", 0, width * .45), ("67890", width * .45 + 2, width)):
        obj = canvas.beginText(48 + left, HEIGHT - 62)
        obj.setTextRenderMode(3)
        obj.setFont("Helvetica", 29)
        obj.setHorizScale(100 * (right - left) / stringWidth(text, "Helvetica", 29))
        obj.textOut(text)
        canvas.drawText(obj)
    canvas.showPage()
    canvas.save()

    # The first line has overlapping but unrelated existing text. Its boundary
    # cannot be identified. The remaining lines should still be saved.
    canvas = Canvas(str(path.with_name("ambiguous.pdf")), pagesize=(WIDTH, HEIGHT), invariant=1)
    canvas.drawImage(ImageReader(scan), 0, 0, WIDTH, HEIGHT)
    for i, (value, n) in enumerate(CASES):
        draw_text(canvas, i, "XYZ" if i == 0 else value[:n], True)
    canvas.showPage()
    canvas.save()


def make(root):
    make_tokens(root / "tokens.pdf")
    saved = (root / "ocr-check-model" / "partial.pdf").read_bytes()
    head, marker, tail = saved.rpartition(b"%MaimaiOCR1 ")
    assert marker and b"startxref" in tail
    # Remove only the optional hint to force a zero-addition save plan.
    raw = head + tail[tail.index(b"startxref"):]
    (root / "tail.pdf").write_bytes(raw + b" " * 192)
    # Readable through PDFium's recovery path, no safe stamp location.
    (root / "nohint.pdf").write_bytes(head + b"%%EOF\r\n")


def check_tokens(source, saved):
    expected = [value for value, _ in CASES]
    parsed = PdfReader(saved)
    assert len(parsed.pages) == 4
    with closing(pdfium.PdfDocument(source)) as before, closing(pdfium.PdfDocument(saved)) as after:
        for i in range(4):
            # Content streams need not be in reading order. Check every character
            # and additionally reconstruct each individual number by location.
            compact = "".join(parsed.pages[i].extract_text().split())
            assert Counter(compact) == Counter("".join(expected)), compact
            with closing(before[i]) as original, closing(after[i]) as page:
                with closing(page.get_textpage()) as text:
                    assert "".join(text.get_text_bounded().split()) == "".join(expected)
                    rows = [[] for _ in CASES]
                    for j in range(text.count_chars()):
                        ch = text.get_text_range(j, 1)
                        if not ch.strip():
                            continue
                        left, bottom, right, top = text.get_charbox(j)
                        row = round((HEIGHT - (top + bottom) / 2 - 52) / 60)
                        assert 0 <= row < len(rows)
                        rows[row].append(((left + right) / 2, ch))
                    actual = ["".join(ch for _, ch in sorted(row)) for row in rows]
                    assert actual == expected, (i, actual)
                assert original.render(scale=2).to_pil().tobytes() == page.render(scale=2).to_pil().tobytes()
    if shutil.which("pdftotext"):
        for i in ("1", "2", "3", "4"):
            data = subprocess.check_output(["pdftotext", "-layout", "-f", i, "-l", i, str(saved), "-"])
            actual = ["".join(row.split()) for row in data.decode("utf-8").splitlines() if row.strip()]
            assert actual == expected, (i, actual)
    print("PASS visible and hidden prefixes, middle and suffix, exact per-row text, identical PDFium rendering")


def check(root):
    def output(case):
        return root / ("ocr-check-" + case) / "partial.pdf"

    # Read the bytes the WebView actually wrote with two independent APIs.
    # Both saves add a completion hint. Only the explicitly omitted row differs.
    demo = Path(__file__).resolve().parents[1] / "manual" / "demo.pdf"
    export, = output("cache").parent.glob("export-*.txt")
    term = "果樹園"
    assert term in export.read_text(encoding="utf-8-sig")
    with closing(pdfium.PdfDocument(demo)) as source, closing(source[0]) as original:
        pixels = original.render(scale=1).to_pil().tobytes()
        for case, hits in (("cache", 1), ("omission", 0)):
            saved = output(case)
            assert b"%MaimaiOCR1 " in saved.read_bytes()
            extracted = PdfReader(saved).pages[0].extract_text()
            assert len(extracted.strip()) > 100 and extracted.count(term) == hits
            with closing(pdfium.PdfDocument(saved)) as pdf, closing(pdf[0]) as page:
                with closing(page.get_textpage()) as text:
                    assert text.get_text_bounded().count(term) == hits
                assert page.render(scale=1).to_pil().tobytes() == pixels
    print("PASS TXT first, intentional omission, completion markers and unchanged page rendering")
    check_tokens(root / "tokens.pdf", output("tokens"))
    assert b"%MaimaiOCR1 " not in output("narrow").read_bytes()
    expected = "123467890" + "".join(text for text, _ in CASES[1:])
    narrow = "".join(PdfReader(output("narrow")).pages[0].extract_text().split())
    assert Counter(narrow) == Counter(expected), narrow
    with closing(pdfium.PdfDocument(root / "narrow.pdf")) as before, closing(pdfium.PdfDocument(output("narrow"))) as after:
        with closing(before[0]) as original, closing(after[0]) as page, closing(page.get_textpage()) as text:
            assert "".join(text.get_text_bounded().split()) == expected
            assert original.render(scale=2).to_pil().tobytes() == page.render(scale=2).to_pil().tobytes()
    split = PdfReader(output("split"))
    assert [bool(p.extract_text().strip()) for p in split.pages] == [False, False, True]
    print("PASS incomplete narrow word held, both cleared halves omitted, other pages searchable")
    assert b"%MaimaiOCR1 " not in output("ambiguous").read_bytes()
    assert output("tail").read_bytes().endswith(b" " * 192)
    assert output("nohint").read_bytes() == (root / "nohint.pdf").read_bytes()
    assert output("empty").read_bytes() == (root / "worker" / "extracted.pdf").read_bytes()
    for case, expected in (("scope", [True, True]), ("clear", [False, True]),
                           ("model", [True, True]), ("inactive", [True, False])):
        actual = [bool(page.extract_text().strip()) for page in PdfReader(output(case)).pages]
        assert actual == expected, (case, actual)
    print("PASS saved scope, tab, model and byte-preserving fallback checks")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=("make", "check"))
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    (make if args.action == "make" else check)(args.directory)
