import { describe, expect, test } from "bun:test"
import { decodeBase64Url, encodeBase64Url, encodeCanonicalJson } from "./canonical-json"
import { mergeDictation, punctuateDictation } from "./dictation-text"
import { buildOAuthExchangePayload, buildSlashSuggestions, parsePairingLink } from "./hub-account"
import { clampRelayChunkSize, isVirtualBridgeHost, MAX_RELAY_CHUNK_BYTES, selectLanUploadCandidates } from "./lan-upload"
import { extractBingResults, stripHtml } from "./local-agent"
import {
  encodeRemoteRequest,
  parseCommandInspection,
  parseHostCapabilities,
  parseInteractiveQuestion,
  parseSessionSelection,
  ResponseAssembler,
} from "./remote-rpc"

describe("HarmonyOS MiaoCore protocol & feature parity", () => {
  test("canonical JSON sorts keys deterministically and matches wire format", () => {
    const encoded = encodeCanonicalJson({ z: 1, a: { c: true, b: [1, -0, null] } })
    expect(encoded).toBe('{"a":{"b":[1,0,null],"c":true},"z":1}')
    const bytes = new TextEncoder().encode("harmony-interop-ok")
    expect(new TextDecoder().decode(decodeBase64Url(encodeBase64Url(bytes)))).toBe("harmony-interop-ok")
  })

  test("dictation merge and Chinese spoken punctuation match iOS/Android", () => {
    expect(mergeDictation("hello", "world")).toBe("hello world")
    expect(mergeDictation("你好", "世界")).toBe("你好世界")
    expect(mergeDictation("你好，", "世界")).toBe("你好，世界")
    expect(punctuateDictation("测试逗号完成句号换行好的感叹号", true)).toBe("测试，完成。\n好的！")
    expect(punctuateDictation("测试逗号", false)).toBe("测试逗号")
  })

  test("LAN upload filters Docker/VM/link-local interfaces and clamps chunk size within 128 KiB", () => {
    expect(isVirtualBridgeHost("172.17.0.1")).toBe(true)
    expect(isVirtualBridgeHost("169.254.1.2")).toBe(true)
    expect(isVirtualBridgeHost("192.168.1.50")).toBe(false)
    const candidates = selectLanUploadCandidates([
      "http://172.18.0.1:9000/upload/1",
      "http://127.0.0.1:9000/upload/1",
      "http://192.168.31.8:9000/upload/1",
      "https://10.0.0.5:8443/upload/1",
    ])
    expect(candidates).toEqual([
      { uploadUrl: "http://192.168.31.8:9000/upload/1", healthUrl: "http://192.168.31.8:9000/health" },
      { uploadUrl: "https://10.0.0.5:8443/upload/1", healthUrl: "https://10.0.0.5:8443/health" },
    ])
    expect(clampRelayChunkSize(512 * 1024)).toBe(MAX_RELAY_CHUNK_BYTES)
    expect(clampRelayChunkSize(1024)).toBe(8 * 1024)
  })

  test("parses host capabilities, /usage inspection windows, terminal AI CLI selection, and interactive questions", () => {
    const caps = parseHostCapabilities({
      protocolVersion: 2,
      features: ["attachments", "fs.list", "commands"],
      commands: [{ name: "usage", description: "Check quota" }],
      maxAttachmentBytes: 262144,
      maxUploadBytes: 104857600,
    })
    expect(caps.protocolVersion).toBe(2)
    expect(caps.commands[0]?.name).toBe("usage")

    const usage = parseCommandInspection(
      {
        command: "/usage",
        title: "智能体使用限额",
        windows: [
          { label: "Gemini Pro", remainingPercent: 12, resetText: "2h" },
          { label: "Claude", remainingPercent: 3 },
        ],
        metrics: [{ label: "Plan", value: "Pro" }],
      },
      "/usage",
    )
    expect(usage.windows[0]?.isWarning).toBe(true)
    expect(usage.windows[1]?.isCritical).toBe(true)
    expect(usage.metrics[0]?.value).toBe("Pro")

    const sel = parseSessionSelection(
      {
        runtime: { id: "agy", kind: "cli", label: "Antigravity CLI", canSwitchModel: true, canSwitchAgent: false },
        current: { model: { providerID: "google", modelID: "gemini-2.5-pro" } },
        models: [{ providerID: "google", id: "gemini-2.5-pro", name: "Gemini 2.5 Pro" }],
      },
      true,
    )
    expect(sel.runtime?.id).toBe("agy")
    expect(sel.currentModelID).toBe("gemini-2.5-pro")

    const q = parseInteractiveQuestion({
      id: "q1",
      questions: [
        {
          header: "部署方式",
          question: "选择目标平台",
          multiple: true,
          options: [
            { label: "Android", description: "Compose" },
            { label: "HarmonyOS", description: "ArkTS" },
          ],
        },
      ],
    })
    expect(q?.items[0]?.multiple).toBe(true)
    expect(q?.items[0]?.options.length).toBe(2)
  })

  test("ResponseAssembler reassembles chunked RPC frames and encodes canonical requests", () => {
    const req = encodeRemoteRequest({
      requestID: "req-1",
      hostID: "host-1",
      runtimeID: "rt-1",
      grantID: "grant-1",
      grantVersion: 1,
      method: "fs.list",
      payload: { path: "/Users/dev" },
    })
    expect(new TextDecoder().decode(req)).toContain('"method":"fs.list"')

    const full = new TextEncoder().encode('{"version":1,"type":"result","requestID":"r1","data":{"ok":true}}')
    const p1 = full.slice(0, 20)
    const p2 = full.slice(20)
    const assembler = new ResponseAssembler()
    expect(
      assembler.append(
        new TextEncoder().encode(
          JSON.stringify({ version: 1, type: "chunk", transferID: "t1", index: 0, total: 2, payload: encodeBase64Url(p1) }),
        ),
      ),
    ).toBeNull()
    const merged = assembler.append(
      new TextEncoder().encode(
        JSON.stringify({ version: 1, type: "chunk", transferID: "t1", index: 1, total: 2, payload: encodeBase64Url(p2) }),
      ),
    )
    expect(new TextDecoder().decode(merged!)).toBe(new TextDecoder().decode(full))
  })

  test("parses pairing URI, builds alphabetical slash suggestions, and parses web search HTML", () => {
    const inv = parsePairingLink("miao://pair?hub=https%3A%2F%2Fhub.mtty.dev&host=h1&runtime=r1&pairing=p1&key=k1&exp=9999999")
    expect(inv?.hubURL).toBe("https://hub.mtty.dev")
    expect(buildOAuthExchangePayload("abc")).toBe('{"code":"abc","client":"harmonyos"}')

    const suggestions = buildSlashSuggestions("/", [{ name: "zebra", description: "z" }, { name: "alpha", description: "a" }])
    expect(suggestions.map((s) => s.command)).toEqual(["/agent", "/alpha", "/diff", "/model", "/usage", "/zebra"])

    const results = extractBingResults(
      '<li class="b_algo"><a href="https://mtty.dev">mtty &amp; miao</a><p>Terminal &amp; agent</p></li>',
    )
    expect(results[0]).toContain("mtty & miao")
    expect(stripHtml("<b>Hi</b>&nbsp;there")).toBe("Hi there")
  })
})
