import { describe, expect, test } from "bun:test"
import {
  detectPreviewKind,
  extractDocxParagraphs,
  extractPptxSlideLines,
  extractXlsxRows,
  parseDelimitedTable,
  parseDocumentPreviewFromBase64,
} from "./doc-preview"

/** Build a minimal valid uncompressed (method 0) ZIP archive for unit testing OOXML parsing. */
function buildStoredZip(files: Record<string, string>): Uint8Array {
  const encoder = new TextEncoder()
  const localParts: Uint8Array[] = []
  const centralParts: Uint8Array[] = []
  let offset = 0

  for (const [name, content] of Object.entries(files)) {
    const nameBytes = encoder.encode(name)
    const dataBytes = encoder.encode(content)
    const local = new Uint8Array(30 + nameBytes.length + dataBytes.length)
    const lv = new DataView(local.buffer)
    lv.setUint32(0, 0x04034b50, true)
    lv.setUint16(4, 20, true)
    lv.setUint16(8, 0, true) // stored
    lv.setUint32(18, dataBytes.length, true)
    lv.setUint32(22, dataBytes.length, true)
    lv.setUint16(26, nameBytes.length, true)
    local.set(nameBytes, 30)
    local.set(dataBytes, 30 + nameBytes.length)
    localParts.push(local)

    const central = new Uint8Array(46 + nameBytes.length)
    const cv = new DataView(central.buffer)
    cv.setUint32(0, 0x02014b50, true)
    cv.setUint16(4, 20, true)
    cv.setUint16(6, 20, true)
    cv.setUint16(10, 0, true)
    cv.setUint32(20, dataBytes.length, true)
    cv.setUint32(24, dataBytes.length, true)
    cv.setUint16(28, nameBytes.length, true)
    cv.setUint32(42, offset, true)
    central.set(nameBytes, 46)
    centralParts.push(central)

    offset += local.length
  }

  const cdOffset = offset
  const cdSize = centralParts.reduce((s, p) => s + p.length, 0)
  const eocd = new Uint8Array(22)
  const ev = new DataView(eocd.buffer)
  ev.setUint32(0, 0x06054b50, true)
  ev.setUint16(8, Object.keys(files).length, true)
  ev.setUint16(10, Object.keys(files).length, true)
  ev.setUint32(12, cdSize, true)
  ev.setUint32(16, cdOffset, true)

  const total = offset + cdSize + eocd.length
  const out = new Uint8Array(total)
  let ptr = 0
  for (const p of [...localParts, ...centralParts, eocd]) {
    out.set(p, ptr)
    ptr += p.length
  }
  return out
}

function bytesToBase64(bytes: Uint8Array): string {
  let bin = ""
  for (const b of bytes) bin += String.fromCharCode(b)
  return btoa(bin)
}

describe("doc-preview", () => {
  test("detects Office, PDF, CSV, and image extensions cleanly", () => {
    expect(detectPreviewKind("report.docx")).toBe("docx")
    expect(detectPreviewKind("slides/week3.pptx")).toBe("pptx")
    expect(detectPreviewKind("grades.xlsx")).toBe("xlsx")
    expect(detectPreviewKind("paper.pdf")).toBe("pdf")
    expect(detectPreviewKind("data.csv")).toBe("csv")
    expect(detectPreviewKind("shot.png")).toBe("image")
  })

  test("parses CSV tables with quoted fields and commas", () => {
    const rows = parseDelimitedTable('Name,Score,Note\n"Alice, A",98,"Great ""work"""\nBob,92,Solid\n')
    expect(rows).toEqual([
      ["Name", "Score", "Note"],
      ["Alice, A", "98", 'Great "work"'],
      ["Bob", "92", "Solid"],
    ])
  })

  test("extracts DOCX paragraphs, PPTX slides, and XLSX shared-string tables from OOXML ZIP archives", async () => {
    const docxZip = buildStoredZip({
      "word/document.xml":
        "<w:document><w:body><w:p><w:r><w:t>上海大学实验报告</w:t></w:r></w:p><w:p><w:r><w:t>结论 &amp; 总结</w:t></w:r></w:p></w:body></w:document>",
    })
    const docx = await parseDocumentPreviewFromBase64("lab.docx", bytesToBase64(docxZip))
    expect(docx.kind).toBe("docx")
    if (docx.kind === "docx") {
      expect(docx.paragraphs).toEqual(["上海大学实验报告", "结论 & 总结"])
    }

    const pptxZip = buildStoredZip({
      "ppt/slides/slide2.xml": "<p:sld><a:p><a:r><a:t>第二页：实验结果</a:t></a:r></a:p></p:sld>",
      "ppt/slides/slide1.xml": "<p:sld><a:p><a:r><a:t>第一页：题目</a:t></a:r></a:p></p:sld>",
    })
    const pptx = await parseDocumentPreviewFromBase64("deck.pptx", bytesToBase64(pptxZip))
    expect(pptx.kind).toBe("pptx")
    if (pptx.kind === "pptx") {
      expect(pptx.slides.map((s) => s.lines[0])).toEqual(["第一页：题目", "第二页：实验结果"])
    }

    const xlsxZip = buildStoredZip({
      "xl/sharedStrings.xml": "<sst><si><t>课程</t></si><si><t>高数A1</t></si></sst>",
      "xl/worksheets/sheet1.xml":
        '<worksheet><sheetData><row><c t="s"><v>0</v></c><c><v>95</v></c></row><row><c t="s"><v>1</v></c><c><v>99</v></c></row></sheetData></worksheet>',
    })
    const xlsx = await parseDocumentPreviewFromBase64("scores.xlsx", bytesToBase64(xlsxZip))
    expect(xlsx.kind).toBe("xlsx")
    if (xlsx.kind === "xlsx") {
      expect(xlsx.rows).toEqual([
        ["课程", "95"],
        ["高数A1", "99"],
      ])
    }

    expect(extractDocxParagraphs("<w:p><w:t>Hi</w:t></w:p>")).toEqual(["Hi"])
    expect(extractPptxSlideLines("<a:p><a:t>Slide</a:t></a:p>")).toEqual(["Slide"])
    expect(extractXlsxRows('<row><c t="inlineStr"><is><t>OK</t></is></c></row>')).toEqual([["OK"]])
  })
})
