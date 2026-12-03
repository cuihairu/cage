#!/usr/bin/env python3
"""Generate merged_cells.xlsx -- the T2.4 merged-cell fixture (stdlib only, reproducible).

Two layout details are deliberately scrambled to force out real addressing/fill logic:
- The data area starts at B2 (the used range does not land on A1): row/column
  addressing must be reported on the sheet grid, not as an offset within the range;
- D3:D4 are merged vertically (D4 has no value in the XML, matching Excel saves):
  the row holding D4 must take the anchor value from D3.

Columns: B=id C=name D=type E=price F=note (column F only has a value in F5, keeping F inside the used range).
"""
import zipfile
from pathlib import Path

OUT = Path(__file__).parent / "merged_cells.xlsx"

CONTENT_TYPES = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
<Default Extension="xml" ContentType="application/xml"/>
<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>
<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>
</Types>"""

ROOT_RELS = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"""

WORKBOOK = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
<sheets><sheet name="Items" sheetId="1" r:id="rId1"/></sheets>
</workbook>"""

WORKBOOK_RELS = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/>
</Relationships>"""

SHEET = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
<dimension ref="B2:F5"/>
<sheetData>
<row r="2"><c r="B2" t="inlineStr"><is><t>id</t></is></c><c r="C2" t="inlineStr"><is><t>name</t></is></c><c r="D2" t="inlineStr"><is><t>type</t></is></c><c r="E2" t="inlineStr"><is><t>price</t></is></c><c r="F2" t="inlineStr"><is><t>note</t></is></c></row>
<row r="3"><c r="B3"><v>1001</v></c><c r="C3" t="inlineStr"><is><t>Sword</t></is></c><c r="D3" t="inlineStr"><is><t>weapon</t></is></c><c r="E3"><v>99</v></c></row>
<row r="4"><c r="B4"><v>1002</v></c><c r="C4" t="inlineStr"><is><t>Shield</t></is></c><c r="E4"><v>250</v></c></row>
<row r="5"><c r="B5"><v>1003</v></c><c r="C5" t="inlineStr"><is><t>Potion</t></is></c><c r="D5" t="inlineStr"><is><t>material</t></is></c><c r="E5"><v>30</v></c><c r="F5" t="inlineStr"><is><t>rare</t></is></c></row>
</sheetData>
<mergeCells count="1"><mergeCell ref="D3:D4"/></mergeCells>
</worksheet>"""


def main() -> None:
    # Fixed timestamp: the same script produces a byte-identical fixture
    with zipfile.ZipFile(OUT, "w", zipfile.ZIP_DEFLATED) as zf:
        for name, content in (
            ("[Content_Types].xml", CONTENT_TYPES),
            ("_rels/.rels", ROOT_RELS),
            ("xl/workbook.xml", WORKBOOK),
            ("xl/_rels/workbook.xml.rels", WORKBOOK_RELS),
            ("xl/worksheets/sheet1.xml", SHEET),
        ):
            info = zipfile.ZipInfo(name, date_time=(2026, 10, 3, 0, 0, 0))
            zf.writestr(info, content, compress_type=zipfile.ZIP_DEFLATED)
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
