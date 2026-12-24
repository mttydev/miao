export type CreatorWidget = {
  id: string
  title: string
  description?: string
  html: string
  height: number
  createdAt: number
}

const STORAGE_KEY = "miao.desktop.creator-widgets.v1"

export function loadCreatorWidgets(): CreatorWidget[] {
  try {
    const raw = localStorage.getItem(STORAGE_KEY)
    if (!raw) return []
    const parsed = JSON.parse(raw)
    if (!Array.isArray(parsed)) return []
    return parsed
      .filter(
        (item): item is CreatorWidget =>
          Boolean(item) &&
          typeof item.id === "string" &&
          typeof item.title === "string" &&
          typeof item.html === "string",
      )
      .map((item) => ({
        id: item.id,
        title: item.title.trim().slice(0, 64),
        description: typeof item.description === "string" ? item.description.trim().slice(0, 160) : undefined,
        html: item.html,
        height: typeof item.height === "number" && Number.isFinite(item.height) ? Math.min(520, Math.max(120, item.height)) : 220,
        createdAt: typeof item.createdAt === "number" ? item.createdAt : Date.now(),
      }))
  } catch {
    return []
  }
}

export function saveCreatorWidgets(widgets: CreatorWidget[]): void {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(widgets))
  } catch {}
}

export function parseWidgetManifestJson(raw: string): CreatorWidget | undefined {
  try {
    const parsed = JSON.parse(raw) as Partial<CreatorWidget>
    if (!parsed || typeof parsed.title !== "string" || typeof parsed.html !== "string") return undefined
    const title = parsed.title.trim()
    const html = parsed.html.trim()
    if (!title || !html) return undefined
    return {
      id:
        typeof parsed.id === "string" && parsed.id.trim()
          ? parsed.id.trim()
          : `w_${crypto.randomUUID().replaceAll("-", "").slice(0, 10)}`,
      title: title.slice(0, 64),
      description: typeof parsed.description === "string" ? parsed.description.trim().slice(0, 160) : undefined,
      html,
      height:
        typeof parsed.height === "number" && Number.isFinite(parsed.height)
          ? Math.min(520, Math.max(120, parsed.height))
          : 220,
      createdAt: typeof parsed.createdAt === "number" ? parsed.createdAt : Date.now(),
    }
  } catch {
    return undefined
  }
}

export function upsertCreatorWidget(list: CreatorWidget[], widget: CreatorWidget): CreatorWidget[] {
  const idx = list.findIndex((item) => item.id === widget.id)
  if (idx < 0) return [widget, ...list]
  return list.map((item, i) => (i === idx ? widget : item))
}

export function removeCreatorWidget(list: CreatorWidget[], id: string): CreatorWidget[] {
  return list.filter((item) => item.id !== id)
}

/**
 * Wraps user/agent widget HTML inside a calm, responsive sandboxed document
 * that matches MiaoDesktop's light/dark theme cleanly.
 */
export function buildSandboxedWidgetSrcDoc(widget: CreatorWidget, dark: boolean): string {
  const bg = dark ? "#141416" : "#ffffff"
  const fg = dark ? "#f2f2f5" : "#18181b"
  const muted = dark ? "#9a9aa6" : "#63636e"
  const border = dark ? "#2a2a30" : "#e5e5ea"
  if (/<!doctype|<html/i.test(widget.html)) return widget.html
  return `<!doctype html>
<html>
<head>
<meta charset="utf-8" />
<style>
  :root { color-scheme: ${dark ? "dark" : "light"}; --bg:${bg}; --fg:${fg}; --muted:${muted}; --border:${border}; --accent:#d4551d; }
  * { box-sizing: border-box; }
  body { margin: 0; padding: 12px; background: var(--bg); color: var(--fg); font: 13px/1.5 -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", sans-serif; }
  button { cursor: pointer; border-radius: 8px; border: 1px solid var(--border); background: transparent; color: var(--fg); padding: 5px 10px; font-size: 12px; }
  button.primary { background: var(--accent); border-color: var(--accent); color: #fff; }
  input { border-radius: 8px; border: 1px solid var(--border); background: transparent; color: var(--fg); padding: 5px 8px; font-size: 12px; }
</style>
</head>
<body>${widget.html}</body>
</html>`
}

export function buildCreatorModePrompt(request: string, isZh: boolean): string {
  const clean = request.trim()
  if (isZh) {
    return [
      `[Creator Mode · 工作区小工具生成]`,
      `请根据需求在当前工作区 \`.miao/widgets/\` 目录下生成一个独立的 JSON 小组件文件（例如 \`.miao/widgets/widget.json\`），格式严格为：`,
      `\`{"id":"slug","title":"组件标题","description":"一句话说明","height":220,"html":"<div ...>...</div><script>...</script>"}\``,
      `要求：纯原生 HTML/CSS/JS（不依赖外网 CDN，适配暗黑/亮色变量 \`--bg/--fg/--muted/--border/--accent\`），写完后直接告诉我文件名，桌面端会自动热挂载到右侧工具箱。`,
      `用户需求：${clean}`,
    ].join("\n")
  }
  return [
    `[Creator Mode · Workspace Widget]`,
    `Create a self-contained widget manifest in \`.miao/widgets/<slug>.json\` with schema:`,
    `\`{"id":"slug","title":"Widget Title","description":"Short summary","height":220,"html":"<div>...</div><script>...</script>"}\``,
    `Use vanilla HTML/CSS/JS only (no external CDN, style with \`--bg/--fg/--muted/--border/--accent\`). Once written, MiaoDesktop hot-mounts it in the sandboxed Creator panel.`,
    `Request: ${clean}`,
  ].join("\n")
}

export function builtinStarterWidgets(isZh: boolean): CreatorWidget[] {
  return [
    {
      id: "starter-pomodoro",
      title: isZh ? "番茄专注钟" : "Pomodoro Timer",
      description: isZh ? "25 分钟专注倒计时，支持暂停与重置" : "25-min focus timer with pause & reset",
      height: 155,
      createdAt: 1,
      html: `<div style="display:flex;flex-direction:column;align-items:center;gap:10px">
  <div id="t" style="font:700 32px/1 ui-monospace,monospace;letter-spacing:1px">25:00</div>
  <div style="display:flex;gap:8px">
    <button class="primary" id="go">${isZh ? "开始" : "Start"}</button>
    <button id="rst">${isZh ? "重置" : "Reset"}</button>
  </div>
</div>
<script>
let left=1500,timer=null;const el=document.getElementById('t'),go=document.getElementById('go');
const draw=()=>{const m=String(Math.floor(left/60)).padStart(2,'0'),s=String(left%60).padStart(2,'0');el.textContent=m+':'+s;};
go.onclick=()=>{if(timer){clearInterval(timer);timer=null;go.textContent='${isZh ? "继续" : "Resume"}';return;}go.textContent='${isZh ? "暂停" : "Pause"}';timer=setInterval(()=>{if(left>0){left--;draw();}else{clearInterval(timer);timer=null;}},1000);};
document.getElementById('rst').onclick=()=>{clearInterval(timer);timer=null;left=1500;draw();go.textContent='${isZh ? "开始" : "Start"}';};
</script>`,
    },
    {
      id: "starter-ddl",
      title: isZh ? "作业 / 任务 DDL 便签" : "Quick DDL Scratchpad",
      description: isZh ? "轻量便签清单，自动保存在组件沙箱内" : "Lightweight task checklist",
      height: 190,
      createdAt: 2,
      html: `<div style="display:flex;gap:6px;margin-bottom:8px">
  <input id="inp" placeholder="${isZh ? "输入截止任务回车添加…" : "Add deadline item…"}" style="flex:1" />
  <button class="primary" id="add">${isZh ? "添加" : "Add"}</button>
</div>
<div id="list" style="display:flex;flex-direction:column;gap:5px;font-size:12px"></div>
<script>
const list=document.getElementById('list'),inp=document.getElementById('inp');
const items=[];
const render=()=>{list.innerHTML=items.map((x,i)=>'<label style="display:flex;align-items:center;gap:6px"><input type="checkbox" '+(x.done?'checked':'')+' onchange="toggle('+i+')" /><span style="'+(x.done?'text-decoration:line-through;opacity:.55':'')+'">'+x.text.replace(/</g,'&lt;')+'</span></label>').join('');};
window.toggle=(i)=>{items[i].done=!items[i].done;render();};
const push=()=>{const v=inp.value.trim();if(!v)return;items.push({text:v,done:false});inp.value='';render();};
document.getElementById('add').onclick=push;
inp.onkeydown=(e)=>{if(e.key==='Enter')push();};
</script>`,
    },
  ]
}
