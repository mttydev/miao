import { describe, expect, test } from "bun:test"
import {
  MAX_ATTACHMENTS,
  TOTAL_INLINE_BASE64_BYTES,
  attachmentBatchError,
  attachmentInlineBase64Bytes,
  base64ByteLength,
  base64EncodedLength,
  bytesToBase64,
  classifyDesktopAttachment,
  composePromptWithLocalAttachments,
  extractOfficeText,
  fitImageDimensions,
  inferAttachmentMime,
  splitLocalAttachmentsFromPrompt,
  utf8ToBase64,
} from "./attachments"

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
    lv.setUint16(8, 0, true)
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
  const cdSize = centralParts.reduce((sum, part) => sum + part.length, 0)
  const eocd = new Uint8Array(22)
  const ev = new DataView(eocd.buffer)
  ev.setUint32(0, 0x06054b50, true)
  ev.setUint16(8, Object.keys(files).length, true)
  ev.setUint16(10, Object.keys(files).length, true)
  ev.setUint32(12, cdSize, true)
  ev.setUint32(16, cdOffset, true)

  const out = new Uint8Array(offset + cdSize + eocd.length)
  let ptr = 0
  for (const part of [...localParts, ...centralParts, eocd]) {
    out.set(part, ptr)
    ptr += part.length
  }
  return out
}

describe("desktop attachments", () => {
  test("routes Office documents to local files and inlines small PDFs and text", () => {
    expect(
      classifyDesktopAttachment({
        name: "绩效定向主题.xlsx",
        type: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        size: 120_000,
      }),
    ).toEqual({
      mode: "local_file",
      mime: "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
    })

    expect(
      classifyDesktopAttachment({
        name: "POA主题.pptx",
        type: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        size: 12 * 1024 * 1024,
      }),
    ).toEqual({
      mode: "local_file",
      mime: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    })

    expect(classifyDesktopAttachment({ name: "report.pdf", type: "application/pdf", size: 500_000 })).toEqual({
      mode: "inline",
      mime: "application/pdf",
    })
    expect(classifyDesktopAttachment({ name: "large.pdf", type: "application/pdf", size: 9 * 1024 * 1024 })).toEqual({
      mode: "local_file",
      mime: "application/pdf",
    })
    expect(classifyDesktopAttachment({ name: "notes.md", type: "", size: 2048 })).toEqual({
      mode: "inline",
      mime: "text/plain",
    })
    expect(classifyDesktopAttachment({ name: "large.md", type: "", size: 600 * 1024 })).toEqual({
      mode: "local_file",
      mime: "text/plain",
    })
    expect(classifyDesktopAttachment({ name: "archive.bin", type: "", size: 1024 })).toEqual({
      mode: "local_file",
      mime: "application/octet-stream",
    })
  })

  test("keeps supported images inline regardless of size so the renderer can normalize them", () => {
    expect(classifyDesktopAttachment({ name: "shot.png", type: "image/png", size: 512_000 })).toEqual({
      mode: "inline",
      mime: "image/png",
    })
    expect(classifyDesktopAttachment({ name: "huge.png", type: "image/png", size: 6 * 1024 * 1024 })).toEqual({
      mode: "inline",
      mime: "image/png",
    })
    expect(inferAttachmentMime("deck.pptx", "")).toBe(
      "application/vnd.openxmlformats-officedocument.presentationml.presentation",
    )
    expect(inferAttachmentMime("photo.jpeg", "")).toBe("image/jpeg")
  })

  test("fits image dimensions inside the 2000px edge budget", () => {
    expect(fitImageDimensions(4000, 240)).toEqual([2000, 120])
    expect(fitImageDimensions(240, 4000)).toEqual([120, 2000])
    expect(fitImageDimensions(800, 600)).toEqual([800, 600])
  })

  test("measures base64 and UTF-8 inline attachment budgets", () => {
    expect(base64ByteLength("QQ==")).toBe(1)
    expect(base64EncodedLength(1)).toBe(4)
    expect(utf8ToBase64("hi")).toBe("aGk=")
    expect(bytesToBase64(new TextEncoder().encode("hi"))).toBe("aGk=")
    expect(attachmentInlineBase64Bytes({ name: "a.png", mime: "image/png", data: "QQ==" })).toBe(4)
    expect(
      attachmentInlineBase64Bytes({
        name: "a.pptx",
        mime: "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        extractedText: "hello",
      }),
    ).toBe(8)
  })

  test("rejects batches over the attachment count or inline media budget", () => {
    const small = { name: "a.png", mime: "image/png", data: "QQ==" }
    expect(
      attachmentBatchError(
        Array.from({ length: MAX_ATTACHMENTS }, () => small),
        [small],
      ),
    ).toBe("too_many")
    const chunk = "A".repeat(TOTAL_INLINE_BASE64_BYTES - 3)
    expect(attachmentBatchError([{ name: "a.png", mime: "image/png", data: chunk }], [small])).toBe("inline_budget")
    expect(attachmentBatchError([small], [small])).toBeUndefined()
  })

  test("extracts bounded text from Office packages", async () => {
    const pptx = buildStoredZip({
      "ppt/slides/slide1.xml":
        "<p:sld><a:p><a:r><a:t>标题</a:t></a:r></a:p><a:p><a:r><a:t>正文</a:t></a:r></a:p></p:sld>",
    })
    expect(await extractOfficeText("deck.pptx", bytesToBase64(pptx))).toBe("--- slide 1 ---\n标题\n正文")

    const docx = buildStoredZip({
      "word/document.xml": "<w:document><w:body><w:p><w:r><w:t>Hello</w:t></w:r></w:p></w:body></w:document>",
    })
    expect(await extractOfficeText("notes.docx", bytesToBase64(docx))).toBe("Hello")
  })

  test("prepends local file attachment paths cleanly ahead of user prompt", () => {
    expect(
      composePromptWithLocalAttachments("读一下 sheet2", [
        { name: "a.xlsx", localPath: "C:\\uploads\\a.xlsx" },
        { name: "b.pptx", localPath: "C:\\uploads\\b.pptx" },
      ]),
    ).toBe("[文件: C:\\uploads\\a.xlsx]\n[文件: C:\\uploads\\b.pptx]\n\n读一下 sheet2")
  })

  test("splits direct and saved local attachment markers back into display chips and prompt body", () => {
    const raw =
      "[文件: D:\\Projects\\喵游画境·CAT ART JOURNEY 合作提案.pptx]\n[附件已保存到本地: C:\\uploads\\legacy.xlsx]\n\n测试文件发送"
    expect(splitLocalAttachmentsFromPrompt(raw)).toEqual({
      files: [
        {
          name: "喵游画境·CAT ART JOURNEY 合作提案.pptx",
          localPath: "D:\\Projects\\喵游画境·CAT ART JOURNEY 合作提案.pptx",
        },
        {
          name: "legacy.xlsx",
          localPath: "C:\\uploads\\legacy.xlsx",
        },
      ],
      body: "测试文件发送",
    })

    expect(splitLocalAttachmentsFromPrompt("普通消息\n第二行")).toEqual({
      files: [],
      body: "普通消息\n第二行",
    })
  })
})
