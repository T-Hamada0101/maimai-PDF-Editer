"""Local stdio integration test for a built EXE. Python 3.10+, no dependencies.

Uses fresh copies only. No job is sent. Optional native prompt testing only declines.
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import queue
import shutil
import struct
import subprocess
import tempfile
import threading
import zipfile


def fixture(pages=3):
    """Minimal pages with individually editable text and vector artwork."""
    bodies = [b"<< /Type /Catalog /Pages 2 0 R >>",
              f"<< /Type /Pages /Count {pages} /Kids [".encode() +
              b" ".join(f"{4+2*i} 0 R".encode() for i in range(pages)) + b"] >>",
              b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>"]
    for i in range(pages):
        content = (f"BT /F1 18 Tf 30 365 Td (Sample {i+1} Alpha Beta) Tj ET\n"
                   "0.2 0.5 0.9 rg 32 50 70 60 re f\n").encode()
        bodies.append((f"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 300 420] "
                       f"/Resources << /Font << /F1 3 0 R >> >> /Contents {5+2*i} 0 R >>").encode())
        bodies.append(f"<< /Length {len(content)} >>\nstream\n".encode()+content+b"endstream")
    pdf = bytearray(b"%PDF-1.7\n%\xc7\xec\x8f\xa2\n")
    offsets = []
    for i, body in enumerate(bodies, 1):
        offsets.append(len(pdf))
        pdf.extend(f"{i} 0 obj\n".encode()+body+b"\nendobj\n")
    start = len(pdf)
    pdf.extend(f"xref\n0 {len(bodies)+1}\n0000000000 65535 f \n".encode())
    for n in offsets:
        pdf.extend(f"{n:010d} 00000 n \n".encode())
    pdf.extend((f"trailer\n<< /Size {len(bodies)+1} /Root 1 0 R >>\n"
                f"startxref\n{start}\n%%EOF\n").encode())
    return bytes(pdf)


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


SEEN = set()


class Client:
    def __init__(self, exe, args=(), version="2025-11-25"):
        self.process = subprocess.Popen([exe, "--mcp", *args], stdin=subprocess.PIPE,
                                        stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                        creationflags=subprocess.CREATE_NO_WINDOW)
        self.lines = queue.Queue()
        self.revisions = {}
        self.num = 0
        self.progress = []
        self.version = version
        self.reader = threading.Thread(target=self.consume, daemon=True)
        self.reader.start()

    def consume(self):
        for line in self.process.stdout:
            self.lines.put(line)
        self.lines.put(None)

    def write(self, obj):
        packet = obj if isinstance(obj, bytes) else json.dumps(
            {"jsonrpc": "2.0", **obj}, ensure_ascii=False, separators=(",", ":")).encode()
        self.process.stdin.write(packet + b"\n")
        self.process.stdin.flush()

    def receive(self):
        raw = self.lines.get(timeout=150)
        if not raw:
            raise AssertionError(("stdio terminated", self.process.poll(), self.process.stderr.read(2048)))
        return json.loads(raw.decode("utf-8"))

    def rpc(self, method, params, cancel=False, expect=None):
        self.num += 1
        self.write({"id": self.num, "method": method, "params": params})
        self.progress = []
        cancelled = False
        while True:
            packet = self.receive()
            assert packet["jsonrpc"] == "2.0"
            if packet.get("method") == "notifications/progress":
                progress = packet["params"]
                assert progress["progressToken"] == "test-token"
                assert not self.progress or progress["progress"] > self.progress[-1]
                self.progress.append(progress["progress"])
                if cancel and len(self.progress) == int(cancel):
                    self.write({"method": "notifications/cancelled", "params": {"requestId": self.num}})
                    # This request is a barrier on the serialized command queue.
                    # MCP senders should not wait for a cancelled request.
                    cancelled = True
                    self.num += 1
                    self.write({"id": self.num, "method": "resources/list"})
                continue
            assert packet["id"] == self.num, (method, packet.keys())
            if cancelled:
                assert packet["result"]=={"resources":[]}
                return None
            if expect is not None:
                assert packet["error"]["code"] == expect, packet
                return
            assert "result" in packet, str(packet)[:512]
            return packet["result"]

    def start(self):
        info = self.rpc("initialize", {"protocolVersion": self.version, "capabilities": {},
                                       "clientInfo": {"name": "pdf-editor-test", "version": "1"}})
        assert info["protocolVersion"] == self.version and "tools" in info["capabilities"]
        self.write({"method": "notifications/initialized"})
        self.rpc("ping", {})
        tools = self.rpc("tools/list", {})["tools"]
        self.names = {t["name"] for t in tools}
        assert len(self.names) == len(tools) and all(
            t["inputSchema"]["additionalProperties"] is False for t in tools)
        return self

    def call(self, name, doc=None, *, fails=None, cancel=False, png=False, **args):
        if doc is not None:
            args["document_id"] = doc
            if name != "pdf_info":
                args.setdefault("revision", self.revisions[doc])
        result = self.rpc("tools/call", {"name": name, "arguments": args,
                          "_meta": {"progressToken": "test-token"}}, cancel)
        SEEN.add(name)
        if cancel:
            assert result is None, "cancelled request was not suppressed"
            return
        data = json.loads(result["content"][0]["text"])
        if self.version in {"2025-11-25", "2025-06-18"}:
            assert data == result["structuredContent"]
        if fails:
            assert result["isError"] and (fails == "*" or data.get("code") == fails), (
                name, fails, str(data)[:320])
            assert len(result["content"]) == 1
            return data
        assert not result["isError"], (name, str(data)[:400])
        if png:
            image = result["content"][1]
            assert image["type"] == "image" and image["mimeType"] == "image/png"
            raw = base64.b64decode(image["data"], validate=True)
            assert raw.startswith(b"\x89PNG\r\n\x1a\n")
            data["_dimensions"] = struct.unpack(">II", raw[16:24])
            data["_png_digest"] = hashlib.sha256(raw).hexdigest()
        if "document_id" in data:
            key = data["document_id"]
            assert doc is None or doc == key
            assert data["revision"] >= self.revisions.get(key, 0)
            self.revisions[key] = data["revision"]
        return data

    def open(self, path):
        return self.call("pdf_open", path=path)["document_id"]

    def __enter__(self):
        return self

    def __exit__(self, exc, *_):
        self.process.stdin.close()
        try:
            code = self.process.wait(timeout=8)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait(timeout=10)
            if not exc:
                raise
            return
        if not exc:
            assert code == 0, (code, self.process.stderr.read(2048))
            assert not self.process.stderr.read(), "unexpected stderr"


def access_checks(exe, root, protected):
    with Client(exe, version="2024-11-05") as c:
        c.write(b"{bad}")
        assert c.receive()["error"]["code"] == -32700
        c.write(b"x" * (2*1024*1024+1))
        assert c.receive()["error"]["code"] == -32600
        c.rpc("tools/list", {}, expect=-32002)
        c.start()
        c.rpc("not_a_method", {}, expect=-32601)
        c.rpc("tools/call", {"name": "worker", "arguments": {}}, expect=-32602)
        assert not c.call("pdf_capabilities")["local_files"]
        c.call("pdf_open", path="native.pdf", fails="permission_denied")
        c.call("pdf_attach_gui", code="invalid", fails="permission_denied")
    with Client(exe, ["--root", root], "2025-03-26") as c:
        c.start()
        doc = c.open("native.pdf")
        for tool, args in [
            ("pdf_text", dict(page=1)), ("pdf_render", dict(page=1)),
            ("pdf_ocr", {}), ("pdf_save_as", dict(path="never.pdf")),
            ("pdf_search", dict(term="Alpha")), ("pdf_overwrite", {}),
            ("pdf_printers", {}), ("pdf_print", dict(printer="test")),
            ("pdf_area_image", dict(page=1, bbox=[0, 0, 20, 20])),
            ("pdf_text_replace_all", dict(preview=True, **{"from": "a", "to": "b"})),
        ]:
            c.call(tool, doc, fails="permission_denied", **args)
        c.call("pdf_close", doc)
        c.call("pdf_info", doc, fails="unknown_document")
        assert not (root/"never.pdf").exists()
    with Client(exe, ["--root", root, "--allow-images", "--allow-write"], "2025-06-18") as c:
        c.start()
        doc = c.open("native.pdf")
        c.call("pdf_render", doc, page=1, png=True)
        c.call("pdf_objects", doc, page=1, kind="text", fails="permission_denied")
        c.call("pdf_export", doc, format="txt", path="leak.txt", fails="permission_denied")
        c.call("pdf_close", doc)
    with Client(exe, ["--root", root, "--allow-text", "--allow-write"]) as c:
        c.start()
        doc = c.open("native.pdf")
        assert "Alpha" in c.call("pdf_text", doc, page=1)["text"]
        c.call("pdf_render", doc, page=1, fails="permission_denied")
        c.call("pdf_page_edit", doc, pages=[1], action="append_image", at=2, path="demo.png", fails="permission_denied")
        c.call("pdf_export", doc, format="png", pages=[1], path="leak.png", fails="permission_denied")
        c.call("pdf_print_preview", doc, fails="permission_denied")
        c.call("pdf_close", doc)
    assert not any((root/p).exists() for p in ["leak.txt","leak.png"])
    with Client(exe, ["--root", root, "--allow-text", "--allow-images", "--allow-write"]) as c:
        c.start()
        for bad in ["../native.pdf",r"..\native.pdf",str(root/"native.pdf"),r"\\localhost\a\b.pdf",
                    "NUL.pdf","a/./b.pdf","bad:stream.pdf","1.pdf.exe","/native.pdf","native.pdf "]:
            c.call("pdf_open",path=bad,fails="invalid_path")
        c.call("pdf_open",path="absent.pdf",fails="file_unavailable")
        (root/"corrupt.pdf").write_bytes(b"invalid PDF data")
        c.call("pdf_open",path="corrupt.pdf",fails="*")
        (root/"review.pdf").write_bytes(fixture()+b"extra data")
        c.call("pdf_open",path="review.pdf",fails="pdf_review_required")
        # EOF outside the bounded preflight window is unconfirmed, even for padding.
        (root/"no-visible-eof.pdf").write_bytes(fixture()+b" "*65536)
        c.call("pdf_open",path="no-visible-eof.pdf",fails="pdf_review_required")
        assert c.call("pdf_capabilities")["open_documents"]==0
        check=c.open("native.pdf")
        assert c.call("pdf_info",check)["input_check"]=="basic_passed"
        c.call("pdf_page_edit",check,action="insert",pages=[1],at=1,path="review.pdf",fails="pdf_review_required")
        assert not c.call("pdf_info",check)["dirty"]
        c.call("pdf_close",check)
        c.call("pdf_open",path="native.pdf",files=["native.pdf"],fails="invalid_arguments")
        alias=root/"alias.pdf"
        os.link(root/"native.pdf",alias)
        try:
            c.call("pdf_open",path=alias.name,fails="invalid_path")
        finally:
            alias.unlink()
        import _winapi
        if hasattr(_winapi, "CreateJunction"):
            _winapi.CreateJunction(str(root.parent), str(root/"redirect"))
            try:
                c.call("pdf_open",path="redirect/outside.pdf",fails="invalid_path")
            finally:
                (root/"redirect").rmdir()
        if protected:
            unprotected = c.open("native.pdf")
            c.call("pdf_page_edit",unprotected,action="insert",pages=[1],at=2,path="protected.pdf",fails="*")
            assert c.call("pdf_info",unprotected)["page_count"]==3
            c.call("pdf_close",unprotected)
            doc = c.open("protected.pdf")
            info = c.call("pdf_info",doc)
            assert info["protected"] and not any(info["permissions"].values())
            for tool, args in [
                ("pdf_text",dict(page=1)),("pdf_objects",dict(page=1,kind="all")),
                ("pdf_render",dict(page=1)),("pdf_search",dict(term="test")),
                ("pdf_ocr",dict(mode="inspect")),("pdf_ocr_list",{}),("pdf_ocr_angle",dict(page=1)),
                ("pdf_ocr_apply",{}),("pdf_export",dict(format="txt",path="leak.txt")),
                ("pdf_extract",dict(pages=[1],path="leak.pdf")),("pdf_print_preview",{}),
                ("pdf_save_as",dict(path="leak.pdf")),("pdf_print",dict(printer="test")),
                ("pdf_page_edit",dict(pages=[1],action="rotate",angle=90))]:
                denied=c.call(tool,doc,fails="protected_pdf",**args)
                assert set(denied)=={"message","code"}
            c.call("pdf_close",doc)
            assert not any((root/p).exists() for p in ["leak.txt","leak.pdf"])
    print("PASS framing, negotiation, path scope, permissions, protected PDF" if protected
          else "PASS framing, negotiation, path scope and permissions", flush=True)


def editing(c, root):
    doc = c.open("native.pdf")
    info = c.call("pdf_info", doc)
    assert info["page_count"] == 3 and info["file_name"] == "native.pdf"
    assert c.call("pdf_render", doc, page=1, edge=420, png=True)["_dimensions"] == (300, 420)
    text = c.call("pdf_text", doc, page=1, coordinates=True)
    assert "Alpha" in text["text"] and text["boxes"] and text["objects"]
    c.call("pdf_text", doc, page=4, fails="invalid_page")
    c.call("pdf_text", doc, page=1, rev=9, fails="invalid_arguments")
    c.call("pdf_page_edit", doc, action="rotate", pages=[1,1], angle=90, fails="invalid_arguments")
    c.call("pdf_text_edit", doc, action="replace", page=1, object_id=100, text="No", fails="*")
    c.call("pdf_text_edit", doc, action="move", page=1, object_id=0, bbox=[-15,2,15,20], fails="*")
    c.call("pdf_print",doc,printer="test",approved=True,fails="invalid_arguments")
    c.call("pdf_print",doc,printer="test",fails="permission_denied")
    c.call("pdf_overwrite",doc,fails="permission_denied")
    c.call("pdf_save_as",doc,path="native.pdf",fails="already_exists")
    c.call("pdf_export",doc,path="inside.exe",format="txt",fails="invalid_path")
    assert c.call("pdf_search",doc,term="ＡＬＰＨＡ",limit=2)["count"] == 2
    matches={"from":"Alpha","to":"Omega"}
    assert c.call("pdf_text_replace_all", doc, **matches)["count"] == 3
    original_revision = c.revisions[doc]
    replaced = c.call("pdf_text_replace_all", doc, preview=False, **matches)
    assert replaced["count"] == 3 and replaced["dirty"]
    assert c.call("pdf_search",doc,term="Omega")["count"]==3
    c.call("pdf_close",doc,fails="unsaved_changes")
    c.call("pdf_undo",doc)
    assert c.call("pdf_search",doc,term="Alpha")["count"]==3
    c.call("pdf_undo",doc,revision=original_revision,fails="conflict")
    c.call("pdf_redo",doc)
    def objects(kind):
        return c.call("pdf_objects",doc,page=1,kind=kind)["objects"]
    def first_id():
        return objects("text")[0]["id"]
    c.call("pdf_text_edit",doc,action="replace",page=1,object_id=first_id(),text="New title")
    assert "New title" in c.call("pdf_text",doc,page=1)["text"]
    c.call("pdf_text_edit",doc,action="move",page=1,object_id=first_id(),bbox=[35,65,200,87])
    c.call("pdf_text_edit",doc,action="delete",page=1,object_id=first_id())
    assert "New title" not in c.call("pdf_text",doc,page=1)["text"]
    c.call("pdf_text_edit",doc,action="add",page=1,bbox=[25,70,250,95],text="MCP testing 日本語")
    assert "日本語" in c.call("pdf_text",doc,page=1)["text"]
    box=[110,120,270,250]
    c.call("pdf_image_edit",doc,page=1,action="add",path="demo.png",bbox=box)
    assert len(objects("images"))==1
    assert isinstance(objects("figures"),list) and objects("all")
    def image_id():
        return objects("images")[0]["id"]
    c.call("pdf_area_image",doc,page=1,object_id=image_id(),png=True)
    c.call("pdf_area_image",doc,page=1,bbox=[20,60,275,270],png=True)
    c.call("pdf_image_edit",doc,page=1,action="move",object_id=image_id(),bbox=[65,100,175,210])
    c.call("pdf_image_edit",doc,page=1,action="replace",object_id=image_id(),bbox=box,path="demo.png")
    c.call("pdf_image_edit",doc,page=1,action="delete",object_id=image_id())
    assert not objects("images")
    def pages(action, pages, **args):
        return c.call("pdf_page_edit",doc,action=action,pages=pages,**args)["page_count"]
    assert pages("blank",[1],at=4)==4
    assert pages("move",[4],at=1)==4
    assert pages("delete",[1])==3
    assert pages("rotate",[2],angle=90)==3
    assert pages("crop",[2],margins=[2,3,2,3])==3
    assert pages("split",[2],vertical=True,fraction=0.45)==4
    assert pages("number",[1,2,3,4],position="right",start=3)==4
    assert pages("insert",[1],at=5,path="native.pdf")==7
    assert pages("append_image",[1],at=8,path="demo.png")==8
    c.call("pdf_print_preview",doc,options={"range":",".join(map(str,range(1,201)))},fails="invalid_arguments")
    printed=c.call("pdf_print_preview",doc,face=1,options={"mode":"booklet","range":"1-4"},png=True)
    assert printed["pages"]==[4,1] and printed["face_count"]==2
    assert printed["_dimensions"][0]>printed["_dimensions"][1]
    c.call("pdf_print_preview",doc,face=2,options={"mode":"single","range":"1"},fails="*")
    c.call("pdf_extract",doc,pages=[1,3],path="nested/partial.pdf")
    extracted=c.open("nested/partial.pdf")
    assert c.call("pdf_info",extracted)["page_count"]==2
    assert "日本語" in c.call("pdf_text",extracted,page=1)["text"]
    c.call("pdf_close",extracted)
    history=c.call("pdf_history",doc)["entries"]
    assert history[-1]["action"]=="pdf_extract" and "日本語" not in json.dumps(history,ensure_ascii=False)
    assert history[-2]["parameters"]["action"]=="append_image"
    assert "native.pdf" not in json.dumps(history) and "demo.png" not in json.dumps(history)
    exported=[
        ("txt","out.txt",{}),("md","out.md",{}),("docx","out.docx",{}),
        ("xlsx","out.xlsx",{}),("pptx","out.pptx",{"layout":"preserve"}),
        ("html","out.html",{"layout":"preserve"}),("txt","text.zip",{"images":"pages"}),
        ("png","one.png",{}),("jpg","one.jpg",{}),("png","two.zip",{"pages":[1,2]})]
    for fmt,path,extra in exported:
        params={"format":fmt,"path":path,"pages":[1],"dpi":96,**extra}
        c.call("pdf_export",doc,**params)
        output=root/path
        assert output.stat().st_size>8
        if output.suffix in {".zip",".docx",".xlsx",".pptx"}:
            with zipfile.ZipFile(output) as z:
                assert z.testzip() is None
    assert "日本語" in (root/"out.txt").read_text(encoding="utf-8-sig")
    c.call("pdf_save_as",doc,path="edited.pdf")
    c.call("pdf_close",doc)
    reopened=c.open("edited.pdf")
    assert c.call("pdf_info",reopened)["page_count"]==8
    assert "日本語" in c.call("pdf_text",reopened,page=1)["text"]
    c.call("pdf_close",reopened)
    # Inject harmless padding so the rewrite has something to compress.
    doc=c.open("padded.pdf")
    prior=c.call("pdf_info",doc)["bytes"]
    assert c.call("pdf_compress",doc)["bytes"]<prior
    c.call("pdf_close",doc,discard=True)
    print("PASS edits, object IDs, history, imposition, extraction, eight export formats, compression",flush=True)


def clipped_text(c,root):
    # Cropping changes the visible page, not the original text object. Both
    # halves after a split still own the full-width object in their own space.
    (root/"boundary.pdf").write_bytes(fixture(4))
    doc=c.open("boundary.pdf")
    def objects(page):
        return c.call("pdf_objects",doc,page=page,kind="text")["objects"]
    def check_bounds(page,expected):
        row,=objects(page)
        assert all(abs(a-b)<0.1 for a,b in zip(row["bbox"],expected)), (row["bbox"],expected)
        return row
    def check_page(page):
        row,=objects(page)
        box=row["bbox"]
        source=dict(page=page,object_id=row["id"])
        # Supplied destinations never inherit the source's exception.
        outside=[-15,2,20,22]
        c.call("pdf_text_edit",doc,**source,action="move",bbox=outside,fails="*")
        c.call("pdf_text_edit",doc,**source,action="replace",text="bad",bbox=outside,fails="*")
        c.call("pdf_text_edit",doc,page=page,action="add",text="bad",bbox=outside,fails="*")
        c.call("pdf_text_edit",doc,**source,action="delete")
        assert not objects(page)
        c.call("pdf_undo",doc)
        source["object_id"]=check_bounds(page,box)["id"]
        c.call("pdf_text_edit",doc,**source,action="replace",text="Edited")
        assert check_bounds(page,box)["text"]=="Edited"
        c.call("pdf_undo",doc)
        assert "Alpha" in check_bounds(page,box)["text"]
    def check_batch(pages,name):
        original={n:objects(n)[0]["bbox"] for n in pages}
        spec={"from":"Alpha","to":"Omega","pages":pages}
        preview=c.call("pdf_text_replace_all",doc,**spec)
        assert preview["count"]==len(pages)
        applied=c.call("pdf_text_replace_all",doc,**spec,preview=False)
        assert applied["count"]==preview["count"]
        for n in pages:
            assert "Omega" in check_bounds(n,original[n])["text"]
        c.call("pdf_undo",doc)
        assert all("Alpha" in objects(n)[0]["text"] for n in pages)
        c.call("pdf_redo",doc)
        c.call("pdf_save_as",doc,path=name)
        c.call("pdf_close",doc)
        return c.open(name)
    c.call("pdf_page_edit",doc,action="crop",pages=[1],margins=[50,0,0,0])
    assert objects(1)[0]["bbox"][0]<-19
    check_page(1)
    doc=check_batch([1,2,3,4],"crop-edited.pdf")
    assert c.call("pdf_search",doc,term="Omega")["count"]==4
    assert c.call("pdf_search",doc,term="Alpha")["count"]==0
    c.call("pdf_close",doc)
    doc=c.open("boundary.pdf")
    c.call("pdf_page_edit",doc,action="split",pages=[1],vertical=True,fraction=.4)
    assert objects(1)[0]["bbox"][2]>120 and objects(2)[0]["bbox"][0]<0
    check_page(1)
    check_page(2)
    doc=check_batch([1,2],"split-edited.pdf")
    assert all("Omega" in objects(n)[0]["text"] for n in (1,2))
    assert "Alpha" in objects(3)[0]["text"]
    # A replacement can change object IDs. Read them again from the latest
    # revision instead of deleting whatever occupies the previous slot.
    for page in (1,2):
        current=objects(page)[0]
        c.call("pdf_text_edit",doc,page=page,action="delete",object_id=current["id"])
        assert not objects(page)
    assert "Alpha" in objects(3)[0]["text"]
    c.call("pdf_close",doc,discard=True)
    # A fully hidden object must stay outside the visible page after editing.
    # Include a second page with its text exactly on the crop edge.
    doc=c.open("boundary.pdf")
    edge=objects(2)[0]["bbox"][0]
    for page,left in ((1,220),(2,edge)):
        c.call("pdf_page_edit",doc,action="crop",pages=[page],margins=[left,0,0,0])
    assert objects(1)[0]["bbox"][2]<0 and abs(objects(2)[0]["bbox"][0])<.01
    def pixels():
        return c.call("pdf_render",doc,page=1,edge=640,png=True)["_png_digest"]
    before=pixels()
    doc=check_batch([1,2],"clipped-outside.pdf")
    assert pixels()==before and "Omega" in objects(1)[0]["text"]
    c.call("pdf_text_edit",doc,page=1,object_id=objects(1)[0]["id"],action="delete")
    assert not objects(1) and pixels()==before
    c.call("pdf_close",doc,discard=True)
    print("PASS clipped text delete, in-place edit, bounds, bulk preview, undo/redo and reopen",flush=True)


def omitted_ocr(c,root):
    # An intentional omission is a final decision for a reviewed full page.
    doc=c.open("scan.pdf")
    term="果樹園"
    def render():
        return c.call("pdf_render",doc,page=1,edge=680,png=True)["_png_digest"]
    original=render()
    lines=c.call("pdf_ocr",doc,pages=[1],mode="manual")["pages"][0]["lines"]
    row,=[l for l in lines if term in l["text"]]
    before=c.call("pdf_ocr_plan",doc)
    assert before["complete"]==1 and before["lines"]>1
    for blank in (" 　", ""):
        c.call("pdf_ocr_correct",doc,page=1,index=row["index"],text=blank)
        plan=c.call("pdf_ocr_plan",doc)
        assert plan["lines"]==before["lines"]-1 and plan["complete"]==1, plan
        assert c.call("pdf_search",doc,term=term)["count"]==0
    assert c.call("pdf_ocr_apply",doc)["ocr_saved"]==[1]
    assert term not in c.call("pdf_text",doc,page=1)["text"]
    assert c.call("pdf_undo",doc)["ocr_saved"]==[]
    restored=c.call("pdf_ocr_plan",doc)
    assert restored["complete"]==1 and restored["lines"]==before["lines"]-1
    saved=c.call("pdf_save_as",doc,path="without-row.pdf")
    assert saved["ocr_saved"]==[1]
    c.call("pdf_close",doc)
    doc=c.open("without-row.pdf")
    assert c.call("pdf_ocr",doc,mode="automatic")["pages"][0]["status"]=="saved"
    assert c.call("pdf_search",doc,term=term)["count"]==0
    assert c.call("pdf_ocr_plan",doc)["lines"]==0
    c.call("pdf_save_as",doc,path="second-pass.pdf")
    c.call("pdf_close",doc)
    doc=c.open("second-pass.pdf")
    text=c.call("pdf_text",doc,page=1)["text"]
    assert len(text)>100 and term not in text and render()==original
    assert digest(root/"without-row.pdf")==digest(root/"second-pass.pdf")
    # Deliberate re-recognition is still available to restore an omission.
    manual=c.call("pdf_ocr",doc,pages=[1],mode="manual")["pages"][0]
    assert any(term in l["text"] and not l["existing"] for l in manual["lines"])
    c.call("pdf_close",doc,discard=True)
    # An explicit whole-page save can also contain only a completion hint.
    doc=c.open("scan.pdf")
    for line in c.call("pdf_ocr",doc,pages=[1],mode="manual")["pages"][0]["lines"]:
        c.call("pdf_ocr_correct",doc,page=1,index=line["index"],text="")
    plan=c.call("pdf_ocr_plan",doc)
    assert plan["lines"]==0 and plan["complete"]==1
    assert c.call("pdf_save_as",doc,path="all-omitted.pdf")["ocr_saved"]==[1]
    c.call("pdf_close",doc)
    doc=c.open("all-omitted.pdf")
    assert c.call("pdf_ocr",doc,mode="automatic")["pages"][0]["status"]=="saved"
    assert not c.call("pdf_text",doc,page=1)["text"].strip() and render()==original
    c.call("pdf_close",doc)
    print("PASS full-page OCR omission survives automatic OCR, resave and manual recheck",flush=True)


def ocr(c,root):
    scan=c.open("scan.pdf")
    sha=digest(root/"scan.pdf")
    original=c.call("pdf_render",scan,page=1,edge=680,png=True)["_png_digest"]
    assert c.call("pdf_ocr_angle",scan,page=1)["angle"] in (0,90,180,270)
    inspected=c.call("pdf_ocr",scan,mode="inspect")["pages"][0]
    assert inspected["eligible"]>0 and all("confidence" in l for l in inspected["lines"])
    assert c.call("pdf_ocr_list",scan)["pages"]==[]
    chosen=next(l for l in inspected["lines"] if l["text"].strip() and not l["existing"] and not l["unchecked"])
    assert not c.call("pdf_search",scan,term=chosen["text"])["hits"]
    x,y,r,b=chosen["bbox"]
    region=[max(x-0.3,0),max(y-0.3,0),r,b]
    partial=c.call("pdf_ocr",scan,pages=[1],region=region,model="mixed-v1")["pages"][0]
    candidate=next(l for l in partial["lines"] if not l["existing"] and not l["unchecked"])
    ref={"page":1,"index":candidate["index"]}
    token="MCP-Review-834"
    c.call("pdf_ocr_correct",scan,**ref,text=token)
    assert c.call("pdf_search",scan,term=token)["hits"][0]["ocr"]
    c.call("pdf_page_edit",scan,pages=[1],action="rotate",angle=90,fails="conflict")
    c.call("pdf_text_edit",scan,page=1,action="add",text="test",bbox=[12,10,150,45],fails="conflict")
    c.call("pdf_ocr",scan,pages=[1],model="standard",fails="*")
    c.call("pdf_export",scan,pages=[1],format="txt",ocr=True,path="reviewed.txt")
    assert token in (root/"reviewed.txt").read_text(encoding="utf-8-sig")
    review=c.call("pdf_ocr_list",scan,page=1)
    assert review["modified"] and review["pages"][0]["lines"][ref["index"]]["text"]==token
    plan=c.call("pdf_ocr_plan",scan)
    assert plan["complete"]==0 and plan["lines"]==partial["eligible"] and not plan["requires_apply"]
    c.call("pdf_ocr_correct",scan,**ref,text=token,visible=True)
    assert c.call("pdf_ocr_plan",scan)["requires_apply"]
    c.call("pdf_save_as",scan,path="reject-visible.pdf",fails="visible_ocr")
    assert not (root/"reject-visible.pdf").exists()
    c.call("pdf_ocr_correct",scan,**ref,text=token)
    c.call("pdf_ocr_apply",scan)
    assert token in c.call("pdf_text",scan,page=1)["text"]
    c.call("pdf_undo",scan)
    assert c.call("pdf_ocr_list",scan,page=1)["modified"]
    c.call("pdf_redo",scan)
    assert token in c.call("pdf_text",scan,page=1)["text"]
    c.call("pdf_undo",scan)
    c.call("pdf_ocr_clear",scan,page=1)
    assert c.call("pdf_search",scan,term=token)["count"]==0
    assert c.call("pdf_ocr",scan,mode="automatic")["pages"][0]["status"]=="excluded"
    c.call("pdf_page_edit",scan,action="split",pages=[1],vertical=True)
    assert c.call("pdf_ocr_list",scan)["excluded"]==[1,2]
    c.call("pdf_undo",scan)
    c.call("pdf_ocr_exclude",scan,page=1,excluded=False)
    automatic=c.call("pdf_ocr",scan,mode="automatic")["pages"][0]
    assert automatic["eligible"]>0
    plan=c.call("pdf_ocr_plan",scan)
    assert plan["lines"]>0 and plan["complete"]==1
    assert c.call("pdf_ocr_plan",scan,include_automatic=False)["lines"]==0
    c.call("pdf_close",scan,fails="unsaved_changes")
    info=c.call("pdf_info",scan)
    assert "automatic_ocr_unsaved" in info["close_blockers"] and info["needs_review"]==[1]
    saved=c.call("pdf_save_as",scan,path="searchable.pdf")
    assert saved["ocr_saved"]==[1] and saved["ocr"]["lines"]==plan["lines"]
    c.call("pdf_close",scan)
    assert digest(root/"scan.pdf")==sha
    doc=c.open("searchable.pdf")
    assert c.call("pdf_render",doc,page=1,edge=680,png=True)["_png_digest"]==original
    assert c.call("pdf_ocr",doc,mode="automatic")["pages"][0]["status"]=="saved"
    manual=c.call("pdf_ocr",doc,pages=[1])["pages"][0]
    assert any(row["existing"] for row in manual["lines"])
    old=next(row for row in manual["lines"] if row["existing"])
    c.call("pdf_ocr_correct",doc,page=1,index=old["index"],text="overwrite",fails="*")
    assert c.call("pdf_ocr_plan",doc)["lines"]==0
    c.call("pdf_save_as",doc,path="second.pdf")
    c.call("pdf_close",doc)
    assert digest(root/"searchable.pdf")==digest(root/"second.pdf")
    doc=c.open("native.pdf")
    multi=c.call("pdf_ocr",doc,details=False)
    assert len(multi["pages"])==3 and c.progress==[0,1,2,3]
    assert all("lines" not in page for page in multi["pages"])
    c.call("pdf_ocr_clear",doc)
    c.call("pdf_close",doc,discard=True)
    print("PASS OCR scope, draft conflict, correction/search, clear, split, cache, no duplicate, identical rendering",flush=True)

    # A fixed 0° is distinct from auto. Re-reading the same scope must
    # preserve edits even if export requests a different default model.
    doc=c.open("scan.pdf")
    chosen=next(l for l in inspected["lines"] if len(l["text"].strip())>2 and not l["existing"] and not l["unchecked"])
    opts=dict(pages=[1],angle=0,region=chosen["bbox"])
    fixed=c.call("pdf_ocr",doc,**opts)["pages"][0]
    assert fixed["manual"]==0 and fixed["orient"] is False
    rows=[l for l in fixed["lines"] if not l["existing"] and not l["unchecked"]]
    index=rows[0]["index"]
    c.call("pdf_ocr_correct",doc,page=1,index=index,text=token)
    repeated=c.call("pdf_ocr",doc,**opts)["pages"][0]
    assert repeated["lines"][index]["text"]==token
    assert c.call("pdf_search",doc,term=token)["count"]==1
    c.call("pdf_export",doc,pages=[1],ocr=True,format="txt",path="scope.txt",model="mixed-v1")
    text=(root/"scope.txt").read_text(encoding="utf-8-sig").strip()
    assert token in text and len(text)<100

    # An accepted no-op save must not force a second discard on close.
    for row in rows:
        c.call("pdf_ocr_correct",doc,page=1,index=row["index"],text="")
    assert c.call("pdf_search",doc,term=token)["count"]==0
    assert c.call("pdf_ocr_plan",doc)["lines"]==0
    c.call("pdf_close",doc,fails="unsaved_changes")
    saved=c.call("pdf_save_as",doc,path="empty.pdf")
    assert saved["ocr_saved"]==[] and not saved["dirty"]
    assert not saved["ocr_modified"] and not saved["close_blockers"]
    assert c.call("pdf_ocr_list",doc)["excluded"]==[1]
    c.call("pdf_page_edit",doc,pages=[1],action="rotate",angle=90)
    c.call("pdf_undo",doc)
    c.call("pdf_close",doc)

    # Clearing a manual draft retires its corrections, but preserves an
    # independent automatic index without re-enabling automatic saving.
    doc=c.open("empty.pdf")
    assert not c.call("pdf_text",doc,page=1)["text"].strip()
    auto=c.call("pdf_ocr",doc,mode="automatic",pages=[1])["pages"][0]
    old=next(l for l in auto["lines"] if len(l["text"].strip())>2 and not l["existing"] and not l["unchecked"])
    term=old["text"].strip()
    assert c.call("pdf_search",doc,term=term)["count"]>0
    review=c.call("pdf_ocr",doc,mode="manual",pages=[1],region=old["bbox"])["pages"][0]
    row=next(l for l in review["lines"] if not l["existing"] and not l["unchecked"])
    c.call("pdf_ocr_correct",doc,page=1,index=row["index"],text=token)
    assert c.call("pdf_search",doc,term=token)["count"]==1
    c.call("pdf_ocr_clear",doc,page=1)
    assert c.call("pdf_search",doc,term=token)["count"]==0
    assert c.call("pdf_search",doc,term=term)["count"]>0
    assert c.call("pdf_ocr_plan",doc)["lines"]==0
    c.call("pdf_close",doc)
    print("PASS fixed angle, repeated edits, scoped export, empty save and automatic search after clear",flush=True)


def cancellation(c,root):
    doc=c.open("long.pdf")
    c.call("pdf_ocr",doc,mode="manual",details=False,cancel=1)
    c.call("pdf_info",doc)
    c.call("pdf_export",doc,path="cancelled.zip",format="png",dpi=200,cancel=2)
    assert not (root/"cancelled.zip").exists()
    c.call("pdf_export",doc,path="retried.png",format="png",pages=[1],dpi=96)
    assert (root/"retried.png").read_bytes()[:4]==b"\x89PNG"
    c.call("pdf_close",doc,discard=True)
    print("PASS cooperative cancellation, no output, successful retry",flush=True)


def declined_overwrite(exe, root):
    """Find only the new test server's confirmation on a synthetic file. Choose No."""
    import ctypes as ct
    from ctypes import wintypes as w
    user = ct.WinDLL("user32", use_last_error=True)
    user.FindWindowExW.argtypes = [w.HWND,w.HWND,w.LPCWSTR,w.LPCWSTR]
    user.FindWindowExW.restype = w.HWND
    user.GetWindowThreadProcessId.argtypes = [w.HWND,ct.POINTER(w.DWORD)]
    user.GetDlgItem.argtypes = [w.HWND,ct.c_int]
    user.GetDlgItem.restype = w.HWND
    user.PostMessageW.argtypes = [w.HWND,w.UINT,w.WPARAM,w.LPARAM]
    path = root / "approval-test.pdf"
    path.write_bytes(fixture())
    before = digest(path)
    declined = threading.Event()
    stop = threading.Event()

    def close_dialog():
        while not stop.wait(0.02):
            hwnd = None
            while True:
                hwnd = user.FindWindowExW(None, hwnd, "#32770", "PDF Editor — AI からの操作の確認")
                if not hwnd:
                    break
                owner = w.DWORD()
                user.GetWindowThreadProcessId(hwnd,ct.byref(owner))
                if owner.value != c.process.pid:
                    continue
                no = user.GetDlgItem(hwnd,7)
                if no and user.PostMessageW(hwnd,0x111,7,no):
                    declined.set()
                    return

    with Client(exe,["--root",root,"--allow-write","--allow-overwrite"]) as c:
        c.start()
        doc=c.open(path.name)
        c.call("pdf_page_edit",doc,pages=[1],action="rotate",angle=90)
        worker=threading.Thread(target=close_dialog,daemon=True)
        worker.start()
        try:
            c.call("pdf_overwrite",doc,fails="declined")
        finally:
            stop.set()
            worker.join(timeout=2)
        assert declined.is_set() and digest(path)==before
        assert c.call("pdf_info",doc)["dirty"]
        # Simulate a separate editor saving a newer version.
        path.write_bytes(fixture(2))
        external=digest(path)
        c.call("pdf_overwrite",doc,fails="conflict")
        assert digest(path)==external and external!=before
        c.call("pdf_save_as",doc,path="approved-as-new.pdf")
        c.call("pdf_close",doc)
    print("PASS native confirmation declined, external change detected, Save As recovered",flush=True)


def main():
    ap=argparse.ArgumentParser(description=__doc__)
    ap.add_argument("exe",type=Path)
    ap.add_argument("--protected",type=Path,help="optional locked fixture")
    ap.add_argument("--work",type=Path,default=None,help="parent for fresh test directory")
    ap.add_argument("--only",choices=("access","editing","clipped_text","ocr","omitted_ocr","cancellation"))
    ap.add_argument("--decline-overwrite",action="store_true",
                    help="show and decline the test server's own overwrite confirmation")
    opt=ap.parse_args()
    exe=opt.exe.resolve(strict=True)
    base=Path(tempfile.mkdtemp(prefix="pdf-mcp-smoke-",dir=opt.work)).resolve()
    root=base/"allowed"
    (root/"nested").mkdir(parents=True)
    print("Artifacts",base,flush=True)
    demo=Path(__file__).resolve().parents[1]/"manual"
    shutil.copyfile(demo/"demo.pdf",root/"scan.pdf")
    shutil.copyfile(demo/"demo.png",root/"demo.png")
    if opt.protected:
        shutil.copyfile(opt.protected,root/"protected.pdf")
    (root/"native.pdf").write_bytes(fixture())
    (root/"long.pdf").write_bytes(fixture(18))
    # Keep the same compressible data, before startxref so EOF and xref stay valid.
    (root/"padded.pdf").write_bytes(fixture().replace(b"startxref",b" "*65536+b"\nstartxref"))
    (base/"outside.pdf").write_bytes(fixture())
    originals={f:digest(f) for f in root.iterdir() if f.is_file()}
    if opt.only in (None,"access"):
        access_checks(exe,root,opt.protected)
        if opt.decline_overwrite:
            declined_overwrite(exe,root)
    if opt.only!="access":
        with Client(exe, ["--root",root,"--allow-text","--allow-images","--allow-write"]) as c:
            c.start()
            for run in [editing,clipped_text,ocr,omitted_ocr,cancellation]:
                if not opt.only or run.__name__==opt.only:
                    run(c,root)
            if not opt.only:
                assert c.names==SEEN, (c.names-SEEN, SEEN-c.names)
                assert c.call("pdf_capabilities")["open_documents"]==0
    assert all(digest(file)==original for file,original in originals.items())
    print(f"PASS {len(SEEN)} tools exercised, originals unchanged",flush=True)


if __name__=="__main__":
    main()
