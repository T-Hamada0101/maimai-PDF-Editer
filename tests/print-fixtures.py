"""Generate synthetic PDF permission tests. No user documents are read."""
from io import BytesIO
from pathlib import Path
from secrets import token_hex
import sys

from PIL import Image, ImageDraw
from pypdf import PdfReader, PdfWriter
from pypdf.constants import UserAccessPermissions
from reportlab.lib.utils import ImageReader
from reportlab.pdfgen.canvas import Canvas

out = Path(sys.argv[1])
out.mkdir(exist_ok=True, parents=True)
src = BytesIO()
pdf = Canvas(src, pagesize=(420, 600))
badge = Image.new("RGB", (200, 120), "#e4f0ff")
pen = ImageDraw.Draw(badge)
pen.rounded_rectangle((45, 20, 153, 100), radius=14, fill="#176fc5")
pen.rectangle((88, 32, 110, 88), fill="white")
pen.rectangle((70, 49, 128, 71), fill="white")
badge.save(out / "image.png")
for n in range(1, 4):
    pdf.setFillColorRGB(.08, .25, .43)
    pdf.setFont("Helvetica-Bold", 22)
    pdf.drawString(36, 540, "ORIGINAL")
    pdf.setStrokeColorRGB(.12, .46, .82)
    pdf.setLineWidth(1.5)
    pdf.line(36, 525, 384, 525)
    pdf.setFont("Helvetica", 13)
    pdf.drawString(36, 492, "Print permissions   /   Sample " + str(n))
    pdf.drawImage(ImageReader(badge), 284, 444, width=100, height=60)
    pdf.setFont("Helvetica", 10)
    pdf.drawString(36, 40, "PDF     /     TEST DOCUMENT")
    pdf.drawRightString(384, 40, str(n) + "  /  3")
    pdf.showPage()
pdf.save()
(out / "plain.pdf").write_bytes(src.getvalue())

for name, flags in {
    "blocked": 8 | 32 | 1024 | 2048,   # no print even though other flags are set
    "print": 4,
    "note": 4 | 32,
    "pages": 4 | 1024,
    "content": 4 | 8,
    "copy": 4 | 16,
    "all": 4 | 8 | 16 | 32 | 1024 | 2048,
}.items():
    writer = PdfWriter(clone_from=BytesIO(src.getvalue()))
    permissions = UserAccessPermissions(0xFFFFF0C0 | 512 | flags)
    writer.encrypt("", token_hex(18), algorithm="AES-256", permissions_flag=permissions)
    target = out / f"{name}.pdf"
    writer.write(target)
    reader = PdfReader(target)
    assert reader.is_encrypted and len(reader.pages) == 3
    assert (int(reader.user_access_permissions) & 0xd3c) == flags
    print(f"{name:8} {flags:04x} {len(reader.pages)} pages")
