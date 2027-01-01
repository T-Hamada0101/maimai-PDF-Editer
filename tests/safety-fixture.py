"""Synthesize local-only PDFs. Usage: python tests/safety-fixture.py OUTPUT_DIR."""
import sys
from pathlib import Path
from reportlab.pdfgen.canvas import Canvas


def generate(folder):
    folder.mkdir(parents=True, exist_ok=True)
    pdf = Canvas(str(folder/'links.pdf'), invariant=1)
    for i, target in enumerate(('https://other.test/pay', 'https://example.test/', 'file:///blocked')):
        y = 730-i*50
        pdf.drawString(70, y, 'example.test')
        pdf.linkURL(target, (69, y-2, 150, y+13), relative=0, thickness=0)
    pdf.showPage()
    pdf.drawString(70, 730, 'No links')
    pdf.showPage()
    pdf.save()
    path = folder/'pages.pdf'
    pdf = Canvas(str(path), invariant=1)
    for n in range(1, 13):
        for k in range(38):
            pdf.drawString(50, 760-k*17, f"Sample #{n}  Item {k}   Qty 120  Total 8550")
        if n%2 == 0:
            pdf.drawString(50, 80, "example.test")
            pdf.linkURL('https://example.test/', (48,77,145,96), relative=0)
        pdf.showPage()
    pdf.save()
    (folder/'review.pdf').write_bytes((folder/'links.pdf').read_bytes()+b'additional data')


if __name__ == "__main__":
    generate(Path(sys.argv[1]))
