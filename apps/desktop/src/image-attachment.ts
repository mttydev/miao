import {
  AttachmentError,
  IMAGE_INPUT_MAX_BYTES,
  IMAGE_MAX_BASE64_BYTES,
  IMAGE_MAX_EDGE,
  IMAGE_TARGET_RAW_BYTES,
  base64ByteLength,
  base64EncodedLength,
  fitImageDimensions,
} from "./attachments"

type DecodedImage = {
  width: number
  height: number
  source: CanvasImageSource
  close?: () => void
}

export async function normalizeImageAttachment(input: {
  name: string
  mime: string
  data: string
}): Promise<{ name: string; mime: string; data: string }> {
  if (base64ByteLength(input.data) > IMAGE_INPUT_MAX_BYTES) throw new AttachmentError("image_input_too_large")
  const blob = base64ToBlob(input.data, input.mime)
  const decoded = await decodeImage(blob)
  try {
    const fitsEdge = Math.max(decoded.width, decoded.height) <= IMAGE_MAX_EDGE
    if (fitsEdge && blob.size <= IMAGE_TARGET_RAW_BYTES && base64EncodedLength(blob.size) <= IMAGE_MAX_BASE64_BYTES) {
      return { name: input.name, mime: input.mime, data: input.data }
    }
    const normalized = await compressImage(decoded, input.mime)
    return { name: input.name, mime: normalized.mime, data: normalized.data }
  } finally {
    decoded.close?.()
  }
}

async function compressImage(decoded: DecodedImage, mime: string): Promise<{ mime: string; data: string }> {
  const types = candidateTypes(mime)
  const qualities = [0.9, 0.8, 0.65, 0.5, 0.35]
  let maxEdge = IMAGE_MAX_EDGE
  for (let round = 0; round < 5; round += 1) {
    const [width, height] = fitImageDimensions(decoded.width, decoded.height, maxEdge)
    const canvas = document.createElement("canvas")
    canvas.width = width
    canvas.height = height
    const context = canvas.getContext("2d")
    if (!context) throw new AttachmentError("image_unreadable")
    for (const type of types) {
      if (type === "image/png") {
        const blob = await drawAndEncode(context, canvas, decoded.source, width, height, type, undefined, false)
        if (blob && fitsBudget(blob)) return { mime: blob.type || type, data: await blobToBase64(blob) }
        continue
      }
      for (const quality of qualities) {
        const blob = await drawAndEncode(
          context,
          canvas,
          decoded.source,
          width,
          height,
          type,
          quality,
          type === "image/jpeg",
        )
        if (blob && fitsBudget(blob)) return { mime: blob.type || type, data: await blobToBase64(blob) }
      }
    }
    maxEdge = Math.max(64, Math.floor(maxEdge * 0.75))
  }
  throw new AttachmentError("image_too_large")
}

function candidateTypes(mime: string): string[] {
  if (mime === "image/png" || mime === "image/gif") return ["image/png", "image/webp", "image/jpeg"]
  if (mime === "image/webp") return ["image/webp", "image/jpeg"]
  return ["image/jpeg"]
}

function fitsBudget(blob: Blob): boolean {
  return blob.size <= IMAGE_TARGET_RAW_BYTES && base64EncodedLength(blob.size) <= IMAGE_MAX_BASE64_BYTES
}

function drawAndEncode(
  context: CanvasRenderingContext2D,
  canvas: HTMLCanvasElement,
  source: CanvasImageSource,
  width: number,
  height: number,
  type: string,
  quality: number | undefined,
  fillWhite: boolean,
): Promise<Blob | undefined> {
  context.clearRect(0, 0, width, height)
  if (fillWhite) {
    context.fillStyle = "#ffffff"
    context.fillRect(0, 0, width, height)
  }
  context.drawImage(source, 0, 0, width, height)
  return new Promise((resolve) => {
    try {
      canvas.toBlob((blob) => resolve(blob ?? undefined), type, quality)
    } catch {
      resolve(undefined)
    }
  })
}

async function decodeImage(blob: Blob): Promise<DecodedImage> {
  if (typeof createImageBitmap === "function") {
    try {
      const bitmap = await createImageBitmap(blob)
      return { width: bitmap.width, height: bitmap.height, source: bitmap, close: () => bitmap.close() }
    } catch {
      // Fall through to the <img> decoder for WebViews without full createImageBitmap support.
    }
  }
  const url = URL.createObjectURL(blob)
  try {
    const image = await new Promise<HTMLImageElement>((resolve, reject) => {
      const element = new Image()
      element.onload = () => resolve(element)
      element.onerror = () => reject(new AttachmentError("image_unreadable"))
      element.src = url
    })
    return {
      width: image.naturalWidth,
      height: image.naturalHeight,
      source: image,
      close: () => URL.revokeObjectURL(url),
    }
  } catch (cause) {
    URL.revokeObjectURL(url)
    throw cause
  }
}

function base64ToBlob(data: string, mime: string): Blob {
  const binary = atob(data)
  const bytes = new Uint8Array(binary.length)
  for (let index = 0; index < binary.length; index += 1) bytes[index] = binary.charCodeAt(index)
  return new Blob([bytes], { type: mime })
}

function blobToBase64(blob: Blob): Promise<string> {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onload = () => resolve(String(reader.result).split(",")[1] ?? "")
    reader.onerror = () => reject(new AttachmentError("image_unreadable"))
    reader.readAsDataURL(blob)
  })
}
