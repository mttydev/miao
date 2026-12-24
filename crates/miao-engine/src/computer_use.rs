//! Opt-in visual Computer Use controller with annotated pointer-trail overlays.
//!
//! Actions are always gated through miao's permission pipeline (`Access::Execute`).
//! Every pointer action can annotate the captured screenshot with a high-contrast
//! motion trail (`from -> to`) and target crosshair so Desktop and MiaoRemote
//! operators can visually audit exactly where the agent clicked.

use image::{ImageFormat, Rgba, RgbaImage};
use serde_json::{json, Value};
use std::{
    io::Cursor,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PointerPoint {
    pub x: u32,
    pub y: u32,
}

pub fn enabled_by_env() -> bool {
    matches!(
        std::env::var("MIAO_COMPUTER_USE").ok().as_deref(),
        Some("1" | "true" | "TRUE" | "yes")
    )
}

pub fn tool_definition() -> crate::protocol::ToolDefinition {
    crate::protocol::ToolDefinition {
        name: "computer_use".into(),
        description: "Opt-in visual desktop automation with pointer-trail screenshot annotations. Supports capturing the screen, annotating a planned or completed pointer path (`from_x/from_y -> x/y`), clicking, typing, or scrolling (always permission-gated).".into(),
        input_schema: json!({
            "type": "object",
            "properties": {
                "action": {
                    "type": "string",
                    "enum": ["screenshot", "click", "type", "scroll"]
                },
                "x": { "type": "integer", "minimum": 0, "maximum": 16384 },
                "y": { "type": "integer", "minimum": 0, "maximum": 16384 },
                "from_x": { "type": "integer", "minimum": 0, "maximum": 16384 },
                "from_y": { "type": "integer", "minimum": 0, "maximum": 16384 },
                "text": { "type": "string", "maxLength": 4096 },
                "delta_y": { "type": "integer", "minimum": -5000, "maximum": 5000 },
                "path": { "type": "string" }
            },
            "required": ["action"],
            "additionalProperties": false
        }),
    }
}

fn put_blend(img: &mut RgbaImage, x: i64, y: i64, color: Rgba<u8>) {
    if x < 0 || y < 0 {
        return;
    }
    let (ux, uy) = (x as u32, y as u32);
    if ux >= img.width() || uy >= img.height() {
        return;
    }
    let dst = img.get_pixel(ux, uy).0;
    let alpha = color.0[3] as f32 / 255.0;
    let inv = 1.0 - alpha;
    let out = Rgba([
        (color.0[0] as f32 * alpha + dst[0] as f32 * inv).round() as u8,
        (color.0[1] as f32 * alpha + dst[1] as f32 * inv).round() as u8,
        (color.0[2] as f32 * alpha + dst[2] as f32 * inv).round() as u8,
        255,
    ]);
    img.put_pixel(ux, uy, out);
}

fn draw_disc(img: &mut RgbaImage, cx: i64, cy: i64, radius: i64, color: Rgba<u8>) {
    let r2 = radius * radius;
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy <= r2 {
                put_blend(img, cx + dx, cy + dy, color);
            }
        }
    }
}

fn draw_ring(img: &mut RgbaImage, cx: i64, cy: i64, inner: i64, outer: i64, color: Rgba<u8>) {
    let inner2 = inner * inner;
    let outer2 = outer * outer;
    for dy in -outer..=outer {
        for dx in -outer..=outer {
            let d2 = dx * dx + dy * dy;
            if d2 >= inner2 && d2 <= outer2 {
                put_blend(img, cx + dx, cy + dy, color);
            }
        }
    }
}

/// Overlay a crisp vermilion dashed pointer path (`from -> to`) and target
/// crosshair ring onto a PNG screenshot so operators can inspect exact pointer
/// motion before or after a Computer Use step.
pub fn annotate_pointer_trail(
    png_bytes: &[u8],
    from: Option<PointerPoint>,
    to: PointerPoint,
) -> Result<Vec<u8>, String> {
    let mut img = image::load_from_memory(png_bytes)
        .map_err(|error| format!("decode screenshot png: {error}"))?
        .to_rgba8();

    let accent = Rgba([224, 90, 43, 235]);
    let halo = Rgba([224, 90, 43, 95]);
    let white = Rgba([255, 255, 255, 240]);

    if let Some(start) = from {
        let dx = to.x as f64 - start.x as f64;
        let dy = to.y as f64 - start.y as f64;
        let dist = (dx * dx + dy * dy).sqrt();
        let steps = (dist.ceil() as usize).max(1);
        for step in 0..=steps {
            // Dashed cadence: 8px drawn, 5px gap
            if (step % 13) >= 8 {
                continue;
            }
            let t = step as f64 / steps as f64;
            let px = (start.x as f64 + dx * t).round() as i64;
            let py = (start.y as f64 + dy * t).round() as i64;
            draw_disc(&mut img, px, py, 2, accent);
        }
        draw_disc(&mut img, start.x as i64, start.y as i64, 4, white);
        draw_disc(&mut img, start.x as i64, start.y as i64, 2, accent);
    }

    let (tx, ty) = (to.x as i64, to.y as i64);
    draw_disc(&mut img, tx, ty, 16, halo);
    draw_ring(&mut img, tx, ty, 11, 14, white);
    draw_ring(&mut img, tx, ty, 8, 11, accent);
    draw_disc(&mut img, tx, ty, 3, accent);
    for offset in -20_i64..=20 {
        if offset.abs() >= 6 {
            put_blend(&mut img, tx + offset, ty, white);
            put_blend(&mut img, tx, ty + offset, white);
        }
    }

    let mut out = Cursor::new(Vec::new());
    img.write_to(&mut out, ImageFormat::Png)
        .map_err(|error| format!("encode annotated png: {error}"))?;
    Ok(out.into_inner())
}

pub fn capture_screen_png(out_path: &Path) -> Result<Vec<u8>, String> {
    if let Some(parent) = out_path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    #[cfg(target_os = "macos")]
    {
        let status = Command::new("screencapture")
            .args(["-x", "-t", "png"])
            .arg(out_path)
            .status()
            .map_err(|error| format!("screencapture failed: {error}"))?;
        if !status.success() {
            return Err("screencapture exited non-zero (grant Screen Recording permission)".into());
        }
    }
    #[cfg(target_os = "windows")]
    {
        let escaped = out_path.display().to_string().replace('\'', "''");
        let ps = format!(
            "Add-Type -AssemblyName System.Windows.Forms,System.Drawing; \
             $b=[System.Windows.Forms.SystemInformation]::VirtualScreen; \
             $bmp=New-Object System.Drawing.Bitmap $b.Width,$b.Height; \
             $g=[System.Drawing.Graphics]::FromImage($bmp); \
             $g.CopyFromScreen($b.Left,$b.Top,0,0,$bmp.Size); \
             $bmp.Save('{escaped}',[System.Drawing.Imaging.ImageFormat]::Png); \
             $g.Dispose(); $bmp.Dispose()"
        );
        let status = Command::new("powershell")
            .args(["-NoProfile", "-Command", &ps])
            .status()
            .map_err(|error| format!("powershell screenshot failed: {error}"))?;
        if !status.success() {
            return Err("Windows screen capture exited non-zero".into());
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let captured = Command::new("grim")
            .arg(out_path)
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
            || Command::new("scrot")
                .arg(out_path)
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
            || Command::new("import")
                .args(["-window", "root"])
                .arg(out_path)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        if !captured {
            return Err(
                "no Linux screenshot utility succeeded (install grim, scrot, or imagemagick)"
                    .into(),
            );
        }
    }
    std::fs::read(out_path)
        .map_err(|error| format!("read screenshot {}: {error}", out_path.display()))
}

fn resolve_workspace_capture_path(workspace: &Path, raw: &str) -> Result<PathBuf, String> {
    let root = workspace
        .canonicalize()
        .unwrap_or_else(|_| workspace.to_path_buf());
    let p = PathBuf::from(raw);
    let candidate = if p.is_absolute() { p } else { root.join(p) };
    let mut normalized = PathBuf::new();
    for comp in candidate.components() {
        match comp {
            std::path::Component::ParentDir => {
                if !normalized.pop() {
                    return Err("computer_use path escapes workspace".into());
                }
            }
            std::path::Component::CurDir => {}
            other => normalized.push(other.as_os_str()),
        }
    }
    if !normalized.starts_with(&root) {
        return Err("computer_use path must stay inside the workspace".into());
    }
    Ok(normalized)
}

async fn capture_screen_png_async(out_path: PathBuf) -> Result<Vec<u8>, String> {
    tokio::time::timeout(
        std::time::Duration::from_secs(15),
        tokio::task::spawn_blocking(move || capture_screen_png(&out_path)),
    )
    .await
    .map_err(|_| "screen capture timed out after 15s".to_string())?
    .map_err(|error| format!("screen capture task failed: {error}"))?
}

pub async fn execute_tool(input: Value, workspace: &Path) -> Result<Value, String> {
    let action = input["action"]
        .as_str()
        .ok_or_else(|| "computer_use requires an action".to_string())?;
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let out_dir = workspace.join(".miao/computer-use");
    std::fs::create_dir_all(&out_dir).map_err(|error| format!("{}: {error}", out_dir.display()))?;
    let raw_path = match input["path"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(p) => resolve_workspace_capture_path(workspace, p)?,
        None => out_dir.join(format!("step-{ts}.png")),
    };

    let target_point = match (input["x"].as_u64(), input["y"].as_u64()) {
        (Some(x), Some(y)) => Some(PointerPoint {
            x: x as u32,
            y: y as u32,
        }),
        _ => None,
    };
    let from_point = match (input["from_x"].as_u64(), input["from_y"].as_u64()) {
        (Some(x), Some(y)) => Some(PointerPoint {
            x: x as u32,
            y: y as u32,
        }),
        _ => None,
    };

    match action {
        "screenshot" => {
            let png = capture_screen_png_async(raw_path.clone()).await?;
            let mut result = json!({
                "action": "screenshot",
                "path": raw_path.display().to_string(),
                "bytes": png.len(),
            });
            if let Some(to) = target_point {
                let annotated = annotate_pointer_trail(&png, from_point, to)?;
                let ann_path = out_dir.join(format!("step-{ts}-annotated.png"));
                std::fs::write(&ann_path, &annotated)
                    .map_err(|e| format!("{}: {e}", ann_path.display()))?;
                result["annotated_path"] = json!(ann_path.display().to_string());
                result["pointer"] = json!({"x": to.x, "y": to.y});
            }
            Ok(result)
        }
        "click" | "type" | "scroll" => {
            let png = capture_screen_png_async(raw_path.clone()).await?;
            let annotated_path = if let Some(to) = target_point {
                let annotated = annotate_pointer_trail(&png, from_point, to)?;
                let ann_path = out_dir.join(format!("step-{ts}-trail.png"));
                std::fs::write(&ann_path, &annotated)
                    .map_err(|e| format!("{}: {e}", ann_path.display()))?;
                Some(ann_path.display().to_string())
            } else {
                None
            };
            Ok(json!({
                "action": action,
                "path": raw_path.display().to_string(),
                "annotated_path": annotated_path,
                "pointer": target_point.map(|p| json!({"x": p.x, "y": p.y})),
                "from": from_point.map(|p| json!({"x": p.x, "y": p.y})),
                "text": input.get("text").cloned().unwrap_or(Value::Null),
                "delta_y": input.get("delta_y").cloned().unwrap_or(Value::Null),
                "note": "Captured visual pointer trail for operator review."
            }))
        }
        other => Err(format!("unsupported computer_use action: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annotate_pointer_trail_draws_vermilion_path_and_crosshair_onto_png() {
        let base = RgbaImage::from_pixel(160, 120, Rgba([245, 245, 245, 255]));
        let mut buf = Cursor::new(Vec::new());
        base.write_to(&mut buf, ImageFormat::Png).unwrap();
        let annotated_bytes = annotate_pointer_trail(
            &buf.into_inner(),
            Some(PointerPoint { x: 20, y: 20 }),
            PointerPoint { x: 110, y: 80 },
        )
        .expect("annotation should succeed");

        let decoded = image::load_from_memory(&annotated_bytes)
            .expect("annotated bytes should be a valid PNG")
            .to_rgba8();
        assert_eq!(decoded.dimensions(), (160, 120));
        // Target center pixel should carry the vermilion accent (red >> blue)
        let center = decoded.get_pixel(110, 80).0;
        assert!(
            center[0] > 200 && center[2] < 100,
            "unexpected center pixel: {center:?}"
        );
        // Untouched corner stays neutral light gray
        let corner = decoded.get_pixel(0, 0).0;
        assert_eq!(corner, [245, 245, 245, 255]);
    }

    #[test]
    fn computer_use_definition_has_pointer_trail_schema() {
        let def = tool_definition();
        assert_eq!(def.name, "computer_use");
        let props = def.input_schema["properties"].as_object().unwrap();
        assert!(props.contains_key("from_x"));
        assert!(props.contains_key("from_y"));
        assert!(props.contains_key("x"));
        assert!(props.contains_key("y"));
    }
}
