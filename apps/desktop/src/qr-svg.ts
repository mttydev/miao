/**
 * Zero-dependency ISO/IEC 18004 QR Code encoder (Byte mode, ECC Level M, Versions 1–10)
 * producing crisp SVG markup locally with zero external network calls or packages.
 */

const GF_EXP = new Uint8Array(512)
const GF_LOG = new Uint8Array(256)
{
  let x = 1
  for (let i = 0; i < 255; i++) {
    GF_EXP[i] = x
    GF_LOG[x] = i
    x <<= 1
    if (x & 0x100) x ^= 0x11d
  }
  for (let i = 255; i < 512; i++) GF_EXP[i] = GF_EXP[i - 255]
}

function gfMul(a: number, b: number): number {
  if (a === 0 || b === 0) return 0
  return GF_EXP[GF_LOG[a] + GF_LOG[b]]
}

function rsGenerator(degree: number): Uint8Array {
  let poly = new Uint8Array([1])
  for (let i = 0; i < degree; i++) {
    const next = new Uint8Array(poly.length + 1)
    for (let j = 0; j < poly.length; j++) {
      next[j] ^= poly[j]
      next[j + 1] ^= gfMul(poly[j], GF_EXP[i])
    }
    poly = next
  }
  return poly
}

function rsRemainder(data: Uint8Array, ecCount: number): Uint8Array {
  const gen = rsGenerator(ecCount)
  const out = new Uint8Array(ecCount)
  for (const byte of data) {
    const factor = byte ^ out[0]
    out.copyWithin(0, 1)
    out[ecCount - 1] = 0
    for (let i = 0; i < ecCount; i++) {
      out[i] ^= gfMul(gen[i + 1], factor)
    }
  }
  return out
}

type VersionSpec = {
  version: number
  totalCodewords: number
  ecPerBlock: number
  blocks: Array<[count: number, dataLen: number]>
  alignment: number[]
}

// ISO/IEC 18004 Table 9 for ECC Level M (Versions 1..10, max 213 UTF-8 bytes)
const VERSION_SPECS: VersionSpec[] = [
  { version: 1, totalCodewords: 26, ecPerBlock: 10, blocks: [[1, 16]], alignment: [] },
  { version: 2, totalCodewords: 44, ecPerBlock: 16, blocks: [[1, 28]], alignment: [6, 18] },
  { version: 3, totalCodewords: 70, ecPerBlock: 26, blocks: [[1, 44]], alignment: [6, 22] },
  { version: 4, totalCodewords: 100, ecPerBlock: 18, blocks: [[2, 32]], alignment: [6, 26] },
  { version: 5, totalCodewords: 134, ecPerBlock: 24, blocks: [[2, 43]], alignment: [6, 30] },
  { version: 6, totalCodewords: 172, ecPerBlock: 16, blocks: [[4, 27]], alignment: [6, 34] },
  { version: 7, totalCodewords: 196, ecPerBlock: 18, blocks: [[4, 31]], alignment: [6, 22, 38] },
  { version: 8, totalCodewords: 242, ecPerBlock: 22, blocks: [[2, 38], [2, 39]], alignment: [6, 24, 42] },
  { version: 9, totalCodewords: 292, ecPerBlock: 22, blocks: [[3, 36], [2, 37]], alignment: [6, 26, 46] },
  { version: 10, totalCodewords: 346, ecPerBlock: 26, blocks: [[4, 43], [1, 44]], alignment: [6, 28, 50] },
]

function totalDataCapacity(spec: VersionSpec): number {
  return spec.blocks.reduce((sum, [count, dataLen]) => sum + count * dataLen, 0)
}

function chooseSpec(byteLen: number): VersionSpec {
  for (const spec of VERSION_SPECS) {
    const countBits = spec.version >= 10 ? 16 : 8
    const neededBits = 4 + countBits + byteLen * 8
    if (Math.ceil(neededBits / 8) <= totalDataCapacity(spec)) return spec
  }
  throw new Error(`QR payload exceeds 213-byte limit (${byteLen} bytes)`)
}

function encodeDataCodewords(bytes: Uint8Array, spec: VersionSpec): Uint8Array {
  const cap = totalDataCapacity(spec)
  const bits: number[] = []
  const pushBits = (value: number, width: number) => {
    for (let i = width - 1; i >= 0; i--) bits.push((value >>> i) & 1)
  }
  // Byte mode indicator (0100)
  pushBits(0b0100, 4)
  pushBits(bytes.length, spec.version >= 10 ? 16 : 8)
  for (const b of bytes) pushBits(b, 8)
  const maxBits = cap * 8
  const terminator = Math.min(4, maxBits - bits.length)
  for (let i = 0; i < terminator; i++) bits.push(0)
  while (bits.length % 8 !== 0) bits.push(0)

  const out = new Uint8Array(cap)
  let pos = 0
  for (let i = 0; i < bits.length; i += 8) {
    let byte = 0
    for (let j = 0; j < 8; j++) byte = (byte << 1) | bits[i + j]
    out[pos++] = byte
  }
  const pads = [0xec, 0x11]
  let padIdx = 0
  while (pos < cap) {
    out[pos++] = pads[padIdx++ & 1]
  }
  return out
}

function interleaveBlocks(data: Uint8Array, spec: VersionSpec): Uint8Array {
  const dataBlocks: Uint8Array[] = []
  const ecBlocks: Uint8Array[] = []
  let offset = 0
  for (const [count, dataLen] of spec.blocks) {
    for (let i = 0; i < count; i++) {
      const slice = data.slice(offset, offset + dataLen)
      offset += dataLen
      dataBlocks.push(slice)
      ecBlocks.push(rsRemainder(slice, spec.ecPerBlock))
    }
  }
  const result = new Uint8Array(spec.totalCodewords)
  let idx = 0
  const maxDataLen = Math.max(...dataBlocks.map((b) => b.length))
  for (let i = 0; i < maxDataLen; i++) {
    for (const block of dataBlocks) {
      if (i < block.length) result[idx++] = block[i]
    }
  }
  for (let i = 0; i < spec.ecPerBlock; i++) {
    for (const block of ecBlocks) {
      result[idx++] = block[i]
    }
  }
  return result
}

function formatBits(mask: number): number {
  // ECC Level M = 00
  const data = (0b00 << 3) | (mask & 0b111)
  let rem = data
  for (let i = 0; i < 10; i++) {
    rem = (rem << 1) ^ ((rem >>> 9) * 0x537)
  }
  return ((data << 10) | rem) ^ 0x5412
}

function versionBits(version: number): number {
  let rem = version
  for (let i = 0; i < 12; i++) {
    rem = (rem << 1) ^ ((rem >>> 11) * 0x1f25)
  }
  return (version << 12) | rem
}

export type QrMatrix = {
  size: number
  version: number
  modules: Uint8Array
}

export function encodeQrMatrix(text: string): QrMatrix {
  const bytes = new TextEncoder().encode(text)
  const spec = chooseSpec(bytes.length)
  const size = spec.version * 4 + 17
  const modules = new Uint8Array(size * size)
  const isFunc = new Uint8Array(size * size)

  const setFunc = (r: number, c: number, dark: boolean) => {
    if (r < 0 || c < 0 || r >= size || c >= size) return
    const idx = r * size + c
    modules[idx] = dark ? 1 : 0
    isFunc[idx] = 1
  }

  // Finder patterns + separators
  const drawFinder = (top: number, left: number) => {
    for (let dr = -1; dr <= 7; dr++) {
      for (let dc = -1; dc <= 7; dc++) {
        const r = top + dr
        const c = left + dc
        if (r < 0 || c < 0 || r >= size || c >= size) continue
        const inOuter = dr >= 0 && dr <= 6 && dc >= 0 && dc <= 6
        const border = dr === 0 || dr === 6 || dc === 0 || dc === 6
        const inner = dr >= 2 && dr <= 4 && dc >= 2 && dc <= 4
        setFunc(r, c, inOuter && (border || inner))
      }
    }
  }
  drawFinder(0, 0)
  drawFinder(0, size - 7)
  drawFinder(size - 7, 0)

  // Timing patterns
  for (let i = 8; i < size - 8; i++) {
    setFunc(6, i, i % 2 === 0)
    setFunc(i, 6, i % 2 === 0)
  }

  // Alignment patterns
  for (const r of spec.alignment) {
    for (const c of spec.alignment) {
      if (isFunc[r * size + c]) continue
      for (let dr = -2; dr <= 2; dr++) {
        for (let dc = -2; dc <= 2; dc++) {
          const dark = Math.max(Math.abs(dr), Math.abs(dc)) !== 1
          setFunc(r + dr, c + dc, dark)
        }
      }
    }
  }

  // Reserve format info + dark module
  for (let i = 0; i <= 8; i++) {
    if (i !== 6) {
      setFunc(8, i, false)
      setFunc(i, 8, false)
    }
  }
  for (let i = 0; i < 8; i++) {
    setFunc(8, size - 1 - i, false)
    if (i < 7) setFunc(size - 1 - i, 8, false)
  }
  setFunc(size - 8, 8, true)

  // Version info for >= 7
  if (spec.version >= 7) {
    const vBits = versionBits(spec.version)
    for (let i = 0; i < 18; i++) {
      const bit = ((vBits >>> i) & 1) === 1
      const a = size - 11 + (i % 3)
      const b = Math.floor(i / 3)
      setFunc(a, b, bit)
      setFunc(b, a, bit)
    }
  }

  // Place interleaved codewords
  const codewords = interleaveBlocks(encodeDataCodewords(bytes, spec), spec)
  let bitIndex = 0
  const totalBits = codewords.length * 8
  for (let right = size - 1; right >= 1; right -= 2) {
    if (right === 6) right = 5
    const upward = (((right + 1) >>> 1) & 1) === 0
    for (let vert = 0; vert < size; vert++) {
      const r = upward ? size - 1 - vert : vert
      for (let j = 0; j < 2; j++) {
        const c = right - j
        const idx = r * size + c
        if (isFunc[idx]) continue
        let dark = false
        if (bitIndex < totalBits) {
          dark = ((codewords[bitIndex >>> 3] >>> (7 - (bitIndex & 7))) & 1) === 1
          bitIndex++
        }
        modules[idx] = dark ? 1 : 0
      }
    }
  }

  const maskInvert = (mask: number, r: number, c: number): boolean => {
    switch (mask) {
      case 0: return (r + c) % 2 === 0
      case 1: return r % 2 === 0
      case 2: return c % 3 === 0
      case 3: return (r + c) % 3 === 0
      case 4: return (Math.floor(r / 2) + Math.floor(c / 3)) % 2 === 0
      case 5: return ((r * c) % 2) + ((r * c) % 3) === 0
      case 6: return (((r * c) % 2) + ((r * c) % 3)) % 2 === 0
      default: return (((r + c) % 2) + ((r * c) % 3)) % 2 === 0
    }
  }

  const applyFormat = (grid: Uint8Array, mask: number) => {
    const bits = formatBits(mask)
    for (let i = 0; i <= 5; i++) grid[i * size + 8] = (bits >>> i) & 1
    grid[7 * size + 8] = (bits >>> 6) & 1
    grid[8 * size + 8] = (bits >>> 7) & 1
    grid[8 * size + 7] = (bits >>> 8) & 1
    for (let i = 9; i < 15; i++) grid[8 * size + (14 - i)] = (bits >>> i) & 1
    for (let i = 0; i < 8; i++) grid[8 * size + (size - 1 - i)] = (bits >>> i) & 1
    for (let i = 8; i < 15; i++) grid[(size - 15 + i) * size + 8] = (bits >>> i) & 1
  }

  const penalty = (grid: Uint8Array): number => {
    let score = 0
    for (let r = 0; r < size; r++) {
      let runLen = 1
      for (let c = 1; c < size; c++) {
        if (grid[r * size + c] === grid[r * size + c - 1]) {
          runLen++
          if (runLen === 5) score += 3
          else if (runLen > 5) score += 1
        } else {
          runLen = 1
        }
      }
    }
    for (let c = 0; c < size; c++) {
      let runLen = 1
      for (let r = 1; r < size; r++) {
        if (grid[r * size + c] === grid[(r - 1) * size + c]) {
          runLen++
          if (runLen === 5) score += 3
          else if (runLen > 5) score += 1
        } else {
          runLen = 1
        }
      }
    }
    for (let r = 0; r < size - 1; r++) {
      for (let c = 0; c < size - 1; c++) {
        const v = grid[r * size + c]
        if (
          v === grid[r * size + c + 1] &&
          v === grid[(r + 1) * size + c] &&
          v === grid[(r + 1) * size + c + 1]
        ) {
          score += 3
        }
      }
    }
    return score
  }

  let bestGrid = modules
  let bestScore = Number.POSITIVE_INFINITY
  for (let mask = 0; mask < 8; mask++) {
    const candidate = modules.slice()
    for (let r = 0; r < size; r++) {
      for (let c = 0; c < size; c++) {
        const idx = r * size + c
        if (!isFunc[idx] && maskInvert(mask, r, c)) {
          candidate[idx] ^= 1
        }
      }
    }
    applyFormat(candidate, mask)
    const s = penalty(candidate)
    if (s < bestScore) {
      bestScore = s
      bestGrid = candidate
    }
  }

  return { size, version: spec.version, modules: bestGrid }
}

export function renderQrSvg(text: string, quietZone = 3): string {
  const { size, modules } = encodeQrMatrix(text)
  const total = size + quietZone * 2
  const paths: string[] = []
  for (let r = 0; r < size; r++) {
    for (let c = 0; c < size; c++) {
      if (modules[r * size + c]) {
        paths.push(`M${c + quietZone},${r + quietZone}h1v1h-1z`)
      }
    }
  }
  return [
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 ${total} ${total}" shape-rendering="crispEdges">`,
    `<rect width="${total}" height="${total}" fill="#ffffff"/>`,
    `<path d="${paths.join("")}" fill="#111111"/>`,
    `</svg>`,
  ].join("")
}
