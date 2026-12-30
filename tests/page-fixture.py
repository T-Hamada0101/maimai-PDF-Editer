"""Generate a long, unprotected page-navigation test PDF without user content."""
import argparse
from pathlib import Path

from reportlab.pdfgen.canvas import Canvas


def make_pdf(path: Path, count: int) -> None:
    if not 501 <= count <= 10_000:
        raise ValueError("Choose between 501 and 10,000 pages")
    path.parent.mkdir(exist_ok=True, parents=True)
    with path.open("xb") as output:
        canvas = Canvas(output, invariant=1)
        for number in range(1, count + 1):
            canvas.drawString(80, 700, f"PDF Test Page {number}")
            canvas.showPage()
        canvas.save()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("output", type=Path)
    parser.add_argument("--pages", type=int, default=2000)
    args = parser.parse_args()
    make_pdf(args.output, args.pages)
