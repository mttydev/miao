import { describe, expect, test } from "bun:test"
import {
  classifyDesktopAttachment,
  composePromptWithLocalAttachments,
  splitLocalAttachmentsFromPrompt,
} from "./attachments"

describe("desktop attachments", () => {
  test("routes Office documents and PDFs to local files instead of inline RPC base64", () => {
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

    expect(
      classifyDesktopAttachment({
        name: "report.pdf",
        type: "application/pdf",
        size: 500_000,
      }),
    ).toEqual({
      mode: "local_file",
      mime: "application/pdf",
    })
  })

  test("keeps small images and small text files inline, and spills oversized ones to local files", () => {
    expect(classifyDesktopAttachment({ name: "shot.png", type: "image/png", size: 512_000 })).toEqual({
      mode: "inline",
      mime: "image/png",
    })
    expect(classifyDesktopAttachment({ name: "huge.png", type: "image/png", size: 6 * 1024 * 1024 })).toEqual({
      mode: "local_file",
      mime: "image/png",
    })
    expect(classifyDesktopAttachment({ name: "notes.md", type: "", size: 2048 })).toEqual({
      mode: "inline",
      mime: "text/plain",
    })
    expect(classifyDesktopAttachment({ name: "archive.bin", type: "", size: 1024 })).toEqual({
      mode: "local_file",
      mime: "application/octet-stream",
    })
  })

  test("prepends local file attachment paths cleanly ahead of user prompt", () => {
    expect(
      composePromptWithLocalAttachments("读一下 sheet2", [
        { name: "a.xlsx", localPath: "C:\\uploads\\a.xlsx" },
        { name: "b.pptx", localPath: "C:\\uploads\\b.pptx" },
      ]),
    ).toBe("[附件已保存到本地: C:\\uploads\\a.xlsx]\n[附件已保存到本地: C:\\uploads\\b.pptx]\n\n读一下 sheet2")
  })

  test("splits saved local attachment markers back into display chips and prompt body", () => {
    const raw =
      "[附件已保存到本地: C:\\Users\\dingz\\AppData\\Local\\ai.miao.desktop\\workspace\\.miao\\uploads\\desktop_f7803351\\喵游画境·CAT ART JOURNEY 合作提案.pptx]\n\n测试文件发送"
    expect(splitLocalAttachmentsFromPrompt(raw)).toEqual({
      files: [
        {
          name: "喵游画境·CAT ART JOURNEY 合作提案.pptx",
          localPath:
            "C:\\Users\\dingz\\AppData\\Local\\ai.miao.desktop\\workspace\\.miao\\uploads\\desktop_f7803351\\喵游画境·CAT ART JOURNEY 合作提案.pptx",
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
