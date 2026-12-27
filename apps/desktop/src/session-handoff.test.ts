import { describe, expect, test } from "bun:test"
import {
  buildMobileHandoffUrl,
  buildRestoredSessionPrompt,
  clampHandoffPayload,
  parseAndVerifyHandoffBundle,
  sealHandoffBundle,
} from "./session-handoff"

describe("session-handoff", () => {
  test("builds both deep-link and universal Hub mobile handoff URLs", () => {
    const deep = buildMobileHandoffUrl({
      hubUrl: "https://hub.miao.biz/",
      hostName: "macbook",
      sessionId: "ses_abc",
    })
    expect(deep).toBe("miao://remote?host=macbook&session=ses_abc&hub=https%3A%2F%2Fhub.miao.biz")

    const web = buildMobileHandoffUrl({
      hubUrl: "https://hub.miao.biz",
      hostName: "macbook",
      sessionId: "ses_abc",
      universal: true,
    })
    expect(web).toBe("https://hub.miao.biz/remote?host=macbook&session=ses_abc")
  })

  test("seals, verifies, and rejects tampered hibernation bundles", async () => {
    const payload = clampHandoffPayload({
      sessionId: "ses_1",
      title: "Fix auth",
      sourceHost: "workstation-a",
      branch: "fix/auth",
      headSha: "abcdef12",
      changedFiles: ["src/auth.ts"],
      dirtyPatch: "diff --git a/src/auth.ts b/src/auth.ts\n+ok\n",
      recap: "Implemented token refresh",
      messages: [
        { role: "user", text: "Fix token refresh" },
        { role: "assistant", text: "Updated src/auth.ts" },
      ],
    })
    const sealed = await sealHandoffBundle(payload)
    expect(sealed.sha256).toHaveLength(64)

    const verified = await parseAndVerifyHandoffBundle(JSON.stringify(sealed))
    expect(verified.sessionId).toBe("ses_1")
    expect(verified.git?.dirtyPatch).toContain("+ok")

    const tampered = JSON.stringify({ ...sealed, title: "Tampered" })
    await expect(parseAndVerifyHandoffBundle(tampered)).rejects.toThrow("SHA-256 verification failed")

    const prompt = buildRestoredSessionPrompt(verified, true, true)
    expect(prompt).toContain("<migrated-session-bundle>")
    expect(prompt).toContain("working-tree patch applied")
    expect(prompt).toContain("Implemented token refresh")
  })
})
