import { describe, expect, test } from "bun:test"

describe("windows startup & webview2 recovery", () => {
  test("Windows Tauri manifest declares webview2-com for ProcessFailed recovery", async () => {
    const cargoToml = await Bun.file(new URL("../src-tauri/Cargo.toml", import.meta.url)).text()
    expect(cargoToml).toContain('webview2-com = "0.38"')
  })

  test("main window builds hidden, applies overlay titlebar before show, and hooks WebView2 crash recovery", async () => {
    const windowsRs = await Bun.file(new URL("../src-tauri/src/windows.rs", import.meta.url)).text()
    const visibleFalseIdx = windowsRs.indexOf(".visible(false)")
    const overlayIdx = windowsRs.indexOf("window.create_overlay_titlebar()", visibleFalseIdx)
    const showIdx = windowsRs.indexOf("let _ = window.show();", visibleFalseIdx)

    expect(visibleFalseIdx).toBeGreaterThan(-1)
    expect(overlayIdx).toBeGreaterThan(visibleFalseIdx)
    expect(showIdx).toBeGreaterThan(overlayIdx)
    expect(windowsRs).toContain("ProcessFailedEventHandler::create")
    expect(windowsRs).toContain("COREWEBVIEW2_PROCESS_FAILED_KIND_BROWSER_PROCESS_EXITED")
    expect(windowsRs).toContain("--disable-gpu-sandbox")
    expect(windowsRs).toContain("--in-process-gpu --disable-gpu --disable-gpu-compositing")
    expect(windowsRs).toContain("webview2-disable-gpu-sandbox.flag")
    expect(windowsRs).toContain("clear_webview2_gpu_caches")
    expect(windowsRs).toContain("sync_webview2_bounds")
  })

  test("app keeps process alive during main window recovery and exposes mark_frontend_ready", async () => {
    const libRs = await Bun.file(new URL("../src-tauri/src/lib.rs", import.meta.url)).text()
    const indexTsx = await Bun.file(new URL("./index.tsx", import.meta.url)).text()

    expect(libRs).toContain("fn mark_frontend_ready(")
    expect(libRs).toContain("windows::is_recovering_main_window()")
    expect(libRs).toContain("api.prevent_exit()")
    expect(indexTsx).toContain('invoke("mark_frontend_ready")')
  })
})
