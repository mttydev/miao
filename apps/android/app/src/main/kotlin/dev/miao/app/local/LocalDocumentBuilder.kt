package dev.miao.app.local

import android.graphics.Color
import android.graphics.Paint
import android.graphics.Typeface
import android.graphics.pdf.PdfDocument
import android.text.Layout
import android.text.StaticLayout
import android.text.TextPaint
import java.io.ByteArrayOutputStream
import java.util.Locale
import java.util.zip.ZipEntry
import java.util.zip.ZipOutputStream

/**
 * Pure on-device generators for real binary .pptx, .docx, .xlsx, and .pdf files
 * with zero third-party dependencies (matching iOS LocalDocumentBuilder).
 */
object LocalDocumentBuilder {
    data class SlideSpec(
        val title: String,
        val subtitle: String? = null,
        val bullets: List<String> = emptyList(),
        val body: String? = null,
        val table: List<List<String>> = emptyList(),
    )

    sealed class DocBlock {
        data class Heading(val level: Int, val text: String) : DocBlock()
        data class Paragraph(val text: String) : DocBlock()
        data class Bullets(val items: List<String>) : DocBlock()
        data class Quote(val text: String) : DocBlock()
        data class Table(val rows: List<List<String>>) : DocBlock()
    }

    data class SheetSpec(
        val name: String,
        val rows: List<List<String>>,
    )

    private data class PptxThemePalette(
        val bg: String,
        val accent: String,
        val title: String,
        val body: String,
        val muted: String,
        val tableHeaderBg: String,
        val tableHeaderText: String,
        val tableAltBg: String,
        val border: String,
    )

    private fun palette(theme: String): PptxThemePalette = when (theme.lowercase(Locale.ROOT).trim()) {
        "dark" -> PptxThemePalette(
            bg = "0F172A", accent = "38BDF8", title = "F8FAFC", body = "E2E8F0", muted = "94A3B8",
            tableHeaderBg = "1E293B", tableHeaderText = "F8FAFC", tableAltBg = "1E293B", border = "334155",
        )
        "green" -> PptxThemePalette(
            bg = "F8FAFC", accent = "059669", title = "064E3B", body = "1F2937", muted = "6B7280",
            tableHeaderBg = "059669", tableHeaderText = "FFFFFF", tableAltBg = "ECFDF5", border = "A7F3D0",
        )
        "warm" -> PptxThemePalette(
            bg = "FFFBF5", accent = "DC2626", title = "1C1917", body = "292524", muted = "78716C",
            tableHeaderBg = "DC2626", tableHeaderText = "FFFFFF", tableAltBg = "FEF2F2", border = "FECACA",
        )
        else -> PptxThemePalette(
            bg = "F8FAFC", accent = "2563EB", title = "0F172A", body = "1E293B", muted = "64748B",
            tableHeaderBg = "2563EB", tableHeaderText = "FFFFFF", tableAltBg = "EFF6FF", border = "CBD5E1",
        )
    }

    private fun xmlEscape(raw: String): String = buildString(raw.length + 16) {
        for (ch in raw) {
            when (ch) {
                '&' -> append("&amp;")
                '<' -> append("&lt;")
                '>' -> append("&gt;")
                '"' -> append("&quot;")
                '\'' -> append("&apos;")
                else -> if (ch.code >= 0x20 || ch == '\n' || ch == '\r' || ch == '\t') append(ch)
            }
        }
    }

    private fun buildZip(entries: List<Pair<String, ByteArray>>): ByteArray {
        val baos = ByteArrayOutputStream()
        ZipOutputStream(baos).use { zos ->
            for ((path, data) in entries) {
                zos.putNextEntry(ZipEntry(path))
                zos.write(data)
                zos.closeEntry()
            }
        }
        return baos.toByteArray()
    }

    // -------------------------------------------------------------------------
    // PPTX Builder (16:9 PresentationML)
    // -------------------------------------------------------------------------

    fun buildPptx(title: String, theme: String, slides: List<SlideSpec>): ByteArray {
        val safeSlides = slides.ifEmpty { listOf(SlideSpec(title = title.ifBlank { "Presentation" })) }
        val pal = palette(theme)
        val entries = mutableListOf<Pair<String, ByteArray>>()

        val contentTypes = buildString {
            append("""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>""")
            append("\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n")
            append("""  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>""")
            append("\n")
            append("""  <Default Extension="xml" ContentType="application/xml"/>""")
            append("\n")
            append("""  <Override PartName="/ppt/presentation.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml"/>""")
            append("\n")
            append("""  <Override PartName="/ppt/slideMasters/slideMaster1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml"/>""")
            append("\n")
            append("""  <Override PartName="/ppt/slideLayouts/slideLayout1.xml" ContentType="application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml"/>""")
            append("\n")
            append("""  <Override PartName="/ppt/theme/theme1.xml" ContentType="application/vnd.openxmlformats-officedocument.theme+xml"/>""")
            for (i in 1..safeSlides.size) {
                append("\n  <Override PartName=\"/ppt/slides/slide$i.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.presentationml.slide+xml\"/>")
            }
            append("\n</Types>")
        }
        entries += "[Content_Types].xml" to contentTypes.toByteArray(Charsets.UTF_8)

        val rootRels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="ppt/presentation.xml"/>
</Relationships>"""
        entries += "_rels/.rels" to rootRels.toByteArray(Charsets.UTF_8)

        val slideIDList = StringBuilder()
        val presRels = StringBuilder().apply {
            append("""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>""")
            append("\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n")
            append("""  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="slideMasters/slideMaster1.xml"/>""")
        }
        for (i in 1..safeSlides.size) {
            val rid = "rId${i + 1}"
            slideIDList.append("    <p:sldId id=\"${255 + i}\" r:id=\"$rid\"/>\n")
            presRels.append("\n  <Relationship Id=\"$rid\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide\" Target=\"slides/slide$i.xml\"/>")
        }
        presRels.append("\n</Relationships>")

        val presentationXML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:presentation xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:sldMasterIdLst><p:sldMasterId id="2147483648" r:id="rId1"/></p:sldMasterIdLst>
  <p:sldIdLst>
$slideIDList  </p:sldIdLst>
  <p:sldSz cx="12192000" cy="6858000" type="screen16x9"/>
  <p:notesSz cx="6858000" cy="9144000"/>
</p:presentation>"""
        entries += "ppt/presentation.xml" to presentationXML.toByteArray(Charsets.UTF_8)
        entries += "ppt/_rels/presentation.xml.rels" to presRels.toString().toByteArray(Charsets.UTF_8)

        val themeXML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<a:theme xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" name="MiaoTheme">
  <a:themeElements>
    <a:clrScheme name="Miao">
      <a:dk1><a:srgbClr val="0F172A"/></a:dk1>
      <a:lt1><a:srgbClr val="FFFFFF"/></a:lt1>
      <a:dk2><a:srgbClr val="1E293B"/></a:dk2>
      <a:lt2><a:srgbClr val="F8FAFC"/></a:lt2>
      <a:accent1><a:srgbClr val="${pal.accent}"/></a:accent1>
      <a:accent2><a:srgbClr val="0EA5E9"/></a:accent2>
      <a:accent3><a:srgbClr val="10B981"/></a:accent3>
      <a:accent4><a:srgbClr val="F59E0B"/></a:accent4>
      <a:accent5><a:srgbClr val="8B5CF6"/></a:accent5>
      <a:accent6><a:srgbClr val="EC4899"/></a:accent6>
      <a:hlink><a:srgbClr val="2563EB"/></a:hlink>
      <a:folHlink><a:srgbClr val="7C3AED"/></a:folHlink>
    </a:clrScheme>
    <a:fontScheme name="Miao">
      <a:majorFont><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/><a:cs typeface="Calibri"/></a:majorFont>
      <a:minorFont><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/><a:cs typeface="Calibri"/></a:minorFont>
    </a:fontScheme>
    <a:fmtScheme name="Miao">
      <a:fillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:fillStyleLst>
      <a:lnStyleLst><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln><a:ln w="9525"><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:ln></a:lnStyleLst>
      <a:effectStyleLst><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle><a:effectStyle><a:effectLst/></a:effectStyle></a:effectStyleLst>
      <a:bgFillStyleLst><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill><a:solidFill><a:schemeClr val="phClr"/></a:solidFill></a:bgFillStyleLst>
    </a:fmtScheme>
  </a:themeElements>
</a:theme>"""
        entries += "ppt/theme/theme1.xml" to themeXML.toByteArray(Charsets.UTF_8)

        val slideMasterXML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldMaster xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
  <p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/>
  <p:sldLayoutIdLst><p:sldLayoutId id="2147483649" r:id="rId1"/></p:sldLayoutIdLst>
</p:sldMaster>"""
        val slideMasterRels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
  <Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/theme" Target="../theme/theme1.xml"/>
</Relationships>"""
        entries += "ppt/slideMasters/slideMaster1.xml" to slideMasterXML.toByteArray(Charsets.UTF_8)
        entries += "ppt/slideMasters/_rels/slideMaster1.xml.rels" to slideMasterRels.toByteArray(Charsets.UTF_8)

        val slideLayoutXML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sldLayout xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" type="blank">
  <p:cSld name="Blank"><p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/></p:spTree></p:cSld>
</p:sldLayout>"""
        val slideLayoutRels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideMaster" Target="../slideMasters/slideMaster1.xml"/>
</Relationships>"""
        entries += "ppt/slideLayouts/slideLayout1.xml" to slideLayoutXML.toByteArray(Charsets.UTF_8)
        entries += "ppt/slideLayouts/_rels/slideLayout1.xml.rels" to slideLayoutRels.toByteArray(Charsets.UTF_8)

        val slideRels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slideLayout" Target="../slideLayouts/slideLayout1.xml"/>
</Relationships>"""

        safeSlides.forEachIndexed { idx, slide ->
            val xml = renderSlideXml(slide, idx, safeSlides.size, title, pal)
            entries += "ppt/slides/slide${idx + 1}.xml" to xml.toByteArray(Charsets.UTF_8)
            entries += "ppt/slides/_rels/slide${idx + 1}.xml.rels" to slideRels.toByteArray(Charsets.UTF_8)
        }

        return buildZip(entries)
    }

    private fun pptxTextBox(id: Int, name: String, x: Int, y: Int, cx: Int, cy: Int, paragraphsXml: String): String = """
<p:sp>
  <p:nvSpPr><p:cNvPr id="$id" name="${xmlEscape(name)}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr>
  <p:spPr>
    <a:xfrm><a:off x="$x" y="$y"/><a:ext cx="$cx" cy="$cy"/></a:xfrm>
    <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
    <a:noFill/>
  </p:spPr>
  <p:txBody>
    <a:bodyPr wrap="square" lIns="91440" tIns="45720" rIns="91440" bIns="45720"/>
    <a:lstStyle/>
    $paragraphsXml
  </p:txBody>
</p:sp>"""

    private fun pptxRect(id: Int, name: String, x: Int, y: Int, cx: Int, cy: Int, fillHex: String): String = """
<p:sp>
  <p:nvSpPr><p:cNvPr id="$id" name="${xmlEscape(name)}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr>
  <p:spPr>
    <a:xfrm><a:off x="$x" y="$y"/><a:ext cx="$cx" cy="$cy"/></a:xfrm>
    <a:prstGeom prst="rect"><a:avLst/></a:prstGeom>
    <a:solidFill><a:srgbClr val="$fillHex"/></a:solidFill>
    <a:ln><a:noFill/></a:ln>
  </p:spPr>
</p:sp>"""

    private fun renderSlideXml(slide: SlideSpec, index: Int, total: Int, deckTitle: String, pal: PptxThemePalette): String {
        val isCover = index == 0 && slide.bullets.isEmpty() && slide.table.isEmpty() && slide.body.isNullOrBlank()
        val shapes = StringBuilder()
        var nextID = 2

        if (isCover) {
            shapes.append(pptxRect(nextID++, "AccentBar", 0, 0, 280000, 6858000, pal.accent))
            val titlePara = """<a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="4400" b="1"><a:solidFill><a:srgbClr val="${pal.title}"/></a:solidFill><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>${xmlEscape(slide.title)}</a:t></a:r></a:p>"""
            shapes.append(pptxTextBox(nextID++, "Title", 960000, 2100000, 10200000, 1600000, titlePara))
            if (!slide.subtitle.isNullOrBlank()) {
                val subPara = """<a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="2200"><a:solidFill><a:srgbClr val="${pal.muted}"/></a:solidFill><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>${xmlEscape(slide.subtitle)}</a:t></a:r></a:p>"""
                shapes.append(pptxTextBox(nextID++, "Subtitle", 960000, 3800000, 10200000, 1100000, subPara))
            }
        } else {
            shapes.append(pptxRect(nextID++, "TopBar", 0, 0, 12192000, 110000, pal.accent))
            val titlePara = """<a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="2800" b="1"><a:solidFill><a:srgbClr val="${pal.title}"/></a:solidFill><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>${xmlEscape(slide.title)}</a:t></a:r></a:p>"""
            shapes.append(pptxTextBox(nextID++, "Heading", 640000, 340000, 10900000, 720000, titlePara))
            var yCursor = 1120000
            if (!slide.subtitle.isNullOrBlank()) {
                val subPara = """<a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="1600"><a:solidFill><a:srgbClr val="${pal.muted}"/></a:solidFill><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>${xmlEscape(slide.subtitle)}</a:t></a:r></a:p>"""
                shapes.append(pptxTextBox(nextID++, "Subheading", 640000, yCursor, 10900000, 440000, subPara))
                yCursor += 500000
            }
            shapes.append(pptxRect(nextID++, "Divider", 640000, yCursor - 40000, 10900000, 20000, pal.border))
            yCursor += 140000

            val bodyLines = StringBuilder()
            if (!slide.body.isNullOrBlank()) {
                for (line in slide.body.lines()) {
                    bodyLines.append("""<a:p><a:pPr algn="l"><a:spcAft><a:spcPts val="1000"/></a:spcAft></a:pPr><a:r><a:rPr lang="zh-CN" sz="1800"><a:solidFill><a:srgbClr val="${pal.body}"/></a:solidFill><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>${xmlEscape(line)}</a:t></a:r></a:p>""")
                }
            }
            for (bullet in slide.bullets) {
                bodyLines.append("""<a:p><a:pPr algn="l" marL="280000" indent="-200000"><a:spcAft><a:spcPts val="1200"/></a:spcAft></a:pPr><a:r><a:rPr lang="zh-CN" sz="1800" b="1"><a:solidFill><a:srgbClr val="${pal.accent}"/></a:solidFill></a:rPr><a:t>• </a:t></a:r><a:r><a:rPr lang="zh-CN" sz="1800"><a:solidFill><a:srgbClr val="${pal.body}"/></a:solidFill><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>${xmlEscape(bullet)}</a:t></a:r></a:p>""")
            }
            if (bodyLines.isNotEmpty()) {
                val height = if (slide.table.isNotEmpty()) 2000000 else (6200000 - yCursor).coerceAtLeast(1500000)
                shapes.append(pptxTextBox(nextID++, "Body", 640000, yCursor, 10900000, height, bodyLines.toString()))
                yCursor += height + 160000
            }

            if (slide.table.isNotEmpty()) {
                val colCount = slide.table.maxOf { it.size }.coerceAtLeast(1)
                val colW = 10900000 / colCount
                val rowH = ((6200000 - yCursor).coerceAtLeast(1200000) / slide.table.size.coerceAtLeast(1)).coerceIn(360000, 620000)
                val gridCols = (0 until colCount).joinToString("") { """<a:gridCol w="$colW"/>""" }
                val rowsXml = slide.table.mapIndexed { rIdx, row ->
                    val isHeader = rIdx == 0
                    val cells = (0 until colCount).joinToString("") { cIdx ->
                        val cellText = row.getOrElse(cIdx) { "" }
                        val fillHex = when {
                            isHeader -> pal.tableHeaderBg
                            rIdx % 2 == 0 -> pal.tableAltBg
                            else -> pal.bg
                        }
                        val txtHex = if (isHeader) pal.tableHeaderText else pal.body
                        val boldAttr = if (isHeader) """ b="1"""" else ""
                        """<a:tc><a:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" sz="1400"$boldAttr><a:solidFill><a:srgbClr val="$txtHex"/></a:solidFill><a:latin typeface="Calibri"/><a:ea typeface="Microsoft YaHei"/></a:rPr><a:t>${xmlEscape(cellText)}</a:t></a:r></a:p></a:txBody><a:tcPr><a:solidFill><a:srgbClr val="$fillHex"/></a:solidFill></a:tcPr></a:tc>"""
                    }
                    """<a:tr h="$rowH">$cells</a:tr>"""
                }.joinToString("")
                val tableH = rowH * slide.table.size
                shapes.append(
                    """<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="${nextID++}" name="Table"/><p:cNvGraphicFramePr><a:graphicFrameLocks noGrp="1"/></p:cNvGraphicFramePr><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="640000" y="$yCursor"/><a:ext cx="10900000" cy="$tableH"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl><a:tblPr firstRow="1" bandRow="1"/><a:tblGrid>$gridCols</a:tblGrid>$rowsXml</a:tbl></a:graphicData></a:graphic></p:graphicFrame>""",
                )
            }

            val footerLeft = """<a:p><a:pPr algn="l"/><a:r><a:rPr lang="zh-CN" sz="1100"><a:solidFill><a:srgbClr val="${pal.muted}"/></a:solidFill></a:rPr><a:t>${xmlEscape(deckTitle)}</a:t></a:r></a:p>"""
            val footerRight = """<a:p><a:pPr algn="r"/><a:r><a:rPr lang="zh-CN" sz="1100"><a:solidFill><a:srgbClr val="${pal.muted}"/></a:solidFill></a:rPr><a:t>${index + 1} / $total</a:t></a:r></a:p>"""
            shapes.append(pptxTextBox(nextID++, "FooterLeft", 640000, 6420000, 8000000, 320000, footerLeft))
            shapes.append(pptxTextBox(nextID++, "FooterRight", 9600000, 6420000, 1940000, 320000, footerRight))
        }

        return """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main">
  <p:cSld>
    <p:bg><p:bgPr><a:solidFill><a:srgbClr val="${pal.bg}"/></a:solidFill><a:effectLst/></p:bgPr></p:bg>
    <p:spTree>
      <p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr>
      <p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>
      $shapes
    </p:spTree>
  </p:cSld>
  <p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>
</p:sld>"""
    }

    // -------------------------------------------------------------------------
    // DOCX Builder (WordprocessingML)
    // -------------------------------------------------------------------------

    fun parseMarkdownBlocks(markdown: String): List<DocBlock> {
        val lines = markdown.replace("\r\n", "\n").split("\n")
        val blocks = mutableListOf<DocBlock>()
        val pendingBullets = mutableListOf<String>()
        val pendingTable = mutableListOf<List<String>>()
        val pendingPara = mutableListOf<String>()

        fun flushPara() {
            if (pendingPara.isNotEmpty()) {
                blocks += DocBlock.Paragraph(pendingPara.joinToString("\n"))
                pendingPara.clear()
            }
        }
        fun flushBullets() {
            if (pendingBullets.isNotEmpty()) {
                blocks += DocBlock.Bullets(pendingBullets.toList())
                pendingBullets.clear()
            }
        }
        fun flushTable() {
            if (pendingTable.isNotEmpty()) {
                blocks += DocBlock.Table(pendingTable.toList())
                pendingTable.clear()
            }
        }

        for (raw in lines) {
            val trimmed = raw.trim()
            if (trimmed.isEmpty()) {
                flushPara(); flushBullets(); flushTable()
                continue
            }
            if (trimmed.startsWith("|") && trimmed.endsWith("|") && trimmed.count { it == '|' } >= 2) {
                flushPara(); flushBullets()
                val cells = trimmed.trim('|').split("|").map { it.trim() }
                val isSep = cells.all { cell -> cell.all { it == '-' || it == ':' || it == ' ' } && cell.contains('-') }
                if (!isSep) pendingTable += cells
                continue
            }
            flushTable()
            when {
                trimmed.startsWith("### ") -> {
                    flushPara(); flushBullets()
                    blocks += DocBlock.Heading(3, trimmed.removePrefix("### ").trim())
                }
                trimmed.startsWith("## ") -> {
                    flushPara(); flushBullets()
                    blocks += DocBlock.Heading(2, trimmed.removePrefix("## ").trim())
                }
                trimmed.startsWith("# ") -> {
                    flushPara(); flushBullets()
                    blocks += DocBlock.Heading(1, trimmed.removePrefix("# ").trim())
                }
                trimmed.startsWith("> ") -> {
                    flushPara(); flushBullets()
                    blocks += DocBlock.Quote(trimmed.removePrefix("> ").trim())
                }
                trimmed.startsWith("- ") || trimmed.startsWith("* ") || trimmed.startsWith("• ") -> {
                    flushPara()
                    pendingBullets += trimmed.substring(2).trim()
                }
                else -> {
                    flushBullets()
                    pendingPara += trimmed
                }
            }
        }
        flushPara(); flushBullets(); flushTable()
        return blocks
    }

    fun buildDocx(title: String?, blocks: List<DocBlock>): ByteArray {
        val contentTypes = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">
  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>
  <Default Extension="xml" ContentType="application/xml"/>
  <Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>
  <Override PartName="/word/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>
</Types>"""
        val rootRels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>
</Relationships>"""
        val docRels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>
</Relationships>"""
        val stylesXML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:style w:type="paragraph" w:default="1" w:styleId="Normal">
    <w:name w:val="Normal"/>
    <w:pPr><w:spacing w:after="140" w:line="320" w:lineRule="auto"/></w:pPr>
    <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Microsoft YaHei"/><w:color w:val="1E293B"/><w:sz w:val="22"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Title">
    <w:name w:val="Title"/>
    <w:pPr><w:spacing w:before="80" w:after="240"/></w:pPr>
    <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Microsoft YaHei"/><w:b/><w:color w:val="0F172A"/><w:sz w:val="44"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading1">
    <w:name w:val="heading 1"/>
    <w:pPr><w:spacing w:before="280" w:after="120"/></w:pPr>
    <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Microsoft YaHei"/><w:b/><w:color w:val="1D4ED8"/><w:sz w:val="32"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading2">
    <w:name w:val="heading 2"/>
    <w:pPr><w:spacing w:before="220" w:after="100"/></w:pPr>
    <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Microsoft YaHei"/><w:b/><w:color w:val="0F172A"/><w:sz w:val="26"/></w:rPr>
  </w:style>
  <w:style w:type="paragraph" w:styleId="Heading3">
    <w:name w:val="heading 3"/>
    <w:pPr><w:spacing w:before="180" w:after="80"/></w:pPr>
    <w:rPr><w:rFonts w:ascii="Calibri" w:hAnsi="Calibri" w:eastAsia="Microsoft YaHei"/><w:b/><w:color w:val="334155"/><w:sz w:val="24"/></w:rPr>
  </w:style>
</w:styles>"""

        val bodyXml = StringBuilder()
        if (!title.isNullOrBlank()) {
            bodyXml.append("<w:p><w:pPr><w:pStyle w:val=\"Title\"/></w:pPr><w:r><w:t>${xmlEscape(title)}</w:t></w:r></w:p>\n")
        }
        for (block in blocks) {
            when (block) {
                is DocBlock.Heading -> {
                    val style = "Heading${block.level.coerceIn(1, 3)}"
                    bodyXml.append("<w:p><w:pPr><w:pStyle w:val=\"$style\"/></w:pPr><w:r><w:t>${xmlEscape(block.text)}</w:t></w:r></w:p>\n")
                }
                is DocBlock.Paragraph -> {
                    bodyXml.append("<w:p><w:r><w:t xml:space=\"preserve\">${xmlEscape(block.text)}</w:t></w:r></w:p>\n")
                }
                is DocBlock.Bullets -> {
                    for (item in block.items) {
                        bodyXml.append("<w:p><w:pPr><w:ind w:left=\"420\" w:hanging=\"220\"/><w:spacing w:after=\"100\"/></w:pPr><w:r><w:rPr><w:b/><w:color w:val=\"2563EB\"/></w:rPr><w:t xml:space=\"preserve\">• </w:t></w:r><w:r><w:t xml:space=\"preserve\">${xmlEscape(item)}</w:t></w:r></w:p>\n")
                    }
                }
                is DocBlock.Quote -> {
                    bodyXml.append("<w:p><w:pPr><w:pBdr><w:left w:val=\"single\" w:sz=\"18\" w:space=\"10\" w:color=\"2563EB\"/></w:pBdr><w:shd w:val=\"clear\" w:fill=\"F1F5F9\"/><w:ind w:left=\"300\"/><w:spacing w:before=\"120\" w:after=\"160\"/></w:pPr><w:r><w:rPr><w:i/><w:color w:val=\"475569\"/></w:rPr><w:t xml:space=\"preserve\">${xmlEscape(block.text)}</w:t></w:r></w:p>\n")
                }
                is DocBlock.Table -> {
                    val colCount = block.rows.maxOfOrNull { it.size }?.coerceAtLeast(1) ?: 1
                    val colWidth = 9026 / colCount
                    val rowsXml = block.rows.mapIndexed { rIdx, row ->
                        val isHeader = rIdx == 0
                        val cells = (0 until colCount).joinToString("") { cIdx ->
                            val cell = row.getOrElse(cIdx) { "" }
                            val shd = when {
                                isHeader -> "<w:shd w:val=\"clear\" w:fill=\"DBEAFE\"/>"
                                rIdx % 2 == 0 -> "<w:shd w:val=\"clear\" w:fill=\"F8FAFC\"/>"
                                else -> ""
                            }
                            val rPr = if (isHeader) "<w:rPr><w:b/><w:color w:val=\"1E3A8A\"/></w:rPr>" else ""
                            "<w:tc><w:tcPr><w:tcW w:w=\"$colWidth\" w:type=\"dxa\"/>$shd</w:tcPr><w:p><w:pPr><w:spacing w:before=\"60\" w:after=\"60\"/></w:pPr><w:r>$rPr<w:t xml:space=\"preserve\">${xmlEscape(cell)}</w:t></w:r></w:p></w:tc>"
                        }
                        "<w:tr>$cells</w:tr>"
                    }.joinToString("")
                    bodyXml.append(
                        """<w:tbl><w:tblPr><w:tblW w:w="9026" w:type="dxa"/><w:tblBorders><w:top w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:left w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:bottom w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:right w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:insideH w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/><w:insideV w:val="single" w:sz="4" w:space="0" w:color="CBD5E1"/></w:tblBorders><w:tblCellMar><w:top w:w="80" w:type="dxa"/><w:left w:w="120" w:type="dxa"/><w:bottom w:w="80" w:type="dxa"/><w:right w:w="120" w:type="dxa"/></w:tblCellMar></w:tblPr>$rowsXml</w:tbl><w:p/>""",
                    )
                }
            }
        }

        val documentXML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <w:body>
    $bodyXml
    <w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440"/></w:sectPr>
  </w:body>
</w:document>"""

        return buildZip(
            listOf(
                "[Content_Types].xml" to contentTypes.toByteArray(Charsets.UTF_8),
                "_rels/.rels" to rootRels.toByteArray(Charsets.UTF_8),
                "word/_rels/document.xml.rels" to docRels.toByteArray(Charsets.UTF_8),
                "word/styles.xml" to stylesXML.toByteArray(Charsets.UTF_8),
                "word/document.xml" to documentXML.toByteArray(Charsets.UTF_8),
            ),
        )
    }

    // -------------------------------------------------------------------------
    // XLSX Builder (SpreadsheetML)
    // -------------------------------------------------------------------------

    private fun excelColumnName(zeroBased: Int): String {
        var n = zeroBased + 1
        val sb = StringBuilder()
        while (n > 0) {
            val rem = (n - 1) % 26
            sb.append(('A'.code + rem).toChar())
            n = (n - 1) / 26
        }
        return sb.reverse().toString()
    }

    private fun sanitizeSheetName(raw: String, fallback: String): String {
        val cleaned = raw.replace(Regex("[\\\\/?*\\[\\]:]"), "").trim().take(31)
        return cleaned.ifEmpty { fallback }
    }

    fun buildXlsx(sheets: List<SheetSpec>): ByteArray {
        val safeSheets = sheets.ifEmpty { listOf(SheetSpec("Sheet1", emptyList())) }
        val entries = mutableListOf<Pair<String, ByteArray>>()

        val contentTypes = buildString {
            append("""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>""")
            append("\n<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\n")
            append("""  <Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>""")
            append("\n")
            append("""  <Default Extension="xml" ContentType="application/xml"/>""")
            append("\n")
            append("""  <Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>""")
            append("\n")
            append("""  <Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>""")
            for (i in 1..safeSheets.size) {
                append("\n  <Override PartName=\"/xl/worksheets/sheet$i.xml\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml\"/>")
            }
            append("\n</Types>")
        }
        entries += "[Content_Types].xml" to contentTypes.toByteArray(Charsets.UTF_8)

        val rootRels = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/>
</Relationships>"""
        entries += "_rels/.rels" to rootRels.toByteArray(Charsets.UTF_8)

        val sheetsTag = StringBuilder()
        val wbRels = StringBuilder().apply {
            append("""<?xml version="1.0" encoding="UTF-8" standalone="yes"?>""")
            append("\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">\n")
            append("""  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>""")
        }
        val usedNames = HashSet<String>()
        safeSheets.forEachIndexed { idx, sheet ->
            var name = sanitizeSheetName(sheet.name, "Sheet${idx + 1}")
            if (!usedNames.add(name.lowercase(Locale.ROOT))) {
                name = sanitizeSheetName("${name.take(27)}_${idx + 1}", "Sheet${idx + 1}")
            }
            val rid = "rId${idx + 2}"
            sheetsTag.append("    <sheet name=\"${xmlEscape(name)}\" sheetId=\"${idx + 1}\" r:id=\"$rid\"/>\n")
            wbRels.append("\n  <Relationship Id=\"$rid\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet\" Target=\"worksheets/sheet${idx + 1}.xml\"/>")
        }
        wbRels.append("\n</Relationships>")

        val workbookXML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">
  <sheets>
$sheetsTag  </sheets>
</workbook>"""
        entries += "xl/workbook.xml" to workbookXML.toByteArray(Charsets.UTF_8)
        entries += "xl/_rels/workbook.xml.rels" to wbRels.toString().toByteArray(Charsets.UTF_8)

        val stylesXML = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  <fonts count="2">
    <font><sz val="11"/><color rgb="FF1E293B"/><name val="Microsoft YaHei"/></font>
    <font><b/><sz val="11"/><color rgb="FF1E3A8A"/><name val="Microsoft YaHei"/></font>
  </fonts>
  <fills count="3">
    <fill><patternFill patternType="none"/></fill>
    <fill><patternFill patternType="gray125"/></fill>
    <fill><patternFill patternType="solid"><fgColor rgb="FFDBEAFE"/><bgColor indexed="64"/></patternFill></fill>
  </fills>
  <borders count="2">
    <border><left/><right/><top/><bottom/><diagonal/></border>
    <border>
      <left style="thin"><color rgb="FFCBD5E1"/></left>
      <right style="thin"><color rgb="FFCBD5E1"/></right>
      <top style="thin"><color rgb="FFCBD5E1"/></top>
      <bottom style="thin"><color rgb="FFCBD5E1"/></bottom>
      <diagonal/>
    </border>
  </borders>
  <cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>
  <cellXfs count="3">
    <xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/>
    <xf numFmtId="0" fontId="1" fillId="2" borderId="1" xfId="0" applyFont="1" applyFill="1" applyBorder="1"/>
    <xf numFmtId="0" fontId="0" fillId="0" borderId="1" xfId="0" applyBorder="1"/>
  </cellXfs>
</styleSheet>"""
        entries += "xl/styles.xml" to stylesXML.toByteArray(Charsets.UTF_8)

        safeSheets.forEachIndexed { idx, sheet ->
            val maxCols = sheet.rows.maxOfOrNull { it.size } ?: 0
            val colWidths = DoubleArray(maxCols) { 10.0 }
            for (row in sheet.rows) {
                row.forEachIndexed { cIdx, v ->
                    val w = v.sumOf { ch -> if (ch.code > 0x7F) 2.0 else 1.1 }
                    colWidths[cIdx] = maxOf(colWidths[cIdx], minOf(42.0, w + 4.0))
                }
            }
            val colsXml = if (maxCols > 0) {
                "<cols>" + colWidths.mapIndexed { cIdx, w ->
                    String.format(Locale.US, "<col min=\"%d\" max=\"%d\" width=\"%.1f\" customWidth=\"1\"/>", cIdx + 1, cIdx + 1, w)
                }.joinToString("") + "</cols>"
            } else ""

            val rowsXml = sheet.rows.mapIndexed { rIdx, row ->
                val rowNum = rIdx + 1
                val styleID = if (rIdx == 0) 1 else 2
                val cellsXml = row.mapIndexed { cIdx, rawVal ->
                    val ref = "${excelColumnName(cIdx)}$rowNum"
                    val trimmed = rawVal.trim()
                    val numVal = if (rIdx > 0) trimmed.toDoubleOrNull() else null
                    when {
                        trimmed.startsWith("=") && trimmed.length > 1 ->
                            "<c r=\"$ref\" s=\"$styleID\"><f>${xmlEscape(trimmed.drop(1))}</f></c>"
                        numVal != null && numVal.isFinite() && !(trimmed.startsWith("0") && trimmed.length > 1 && !trimmed.startsWith("0.")) ->
                            "<c r=\"$ref\" s=\"$styleID\"><v>$trimmed</v></c>"
                        else ->
                            "<c r=\"$ref\" s=\"$styleID\" t=\"inlineStr\"><is><t xml:space=\"preserve\">${xmlEscape(rawVal)}</t></is></c>"
                    }
                }.joinToString("")
                "<row r=\"$rowNum\">$cellsXml</row>"
            }.joinToString("\n")

            val sheetXml = """<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">
  $colsXml
  <sheetData>
$rowsXml
  </sheetData>
</worksheet>"""
            entries += "xl/worksheets/sheet${idx + 1}.xml" to sheetXml.toByteArray(Charsets.UTF_8)
        }

        return buildZip(entries)
    }

    // -------------------------------------------------------------------------
    // PDF Builder (Native Android PdfDocument with full CJK wrapping)
    // -------------------------------------------------------------------------

    fun buildPdf(title: String?, content: String): ByteArray {
        val pageWidth = 595 // A4 pt
        val pageHeight = 842
        val marginX = 48f
        val marginTop = 52f
        val marginBottom = 56f
        val usableWidth = (pageWidth - marginX * 2).toInt()
        val maxY = pageHeight - marginBottom

        val doc = PdfDocument()
        var pageNum = 0
        var page: PdfDocument.Page? = null
        var y = marginTop

        val footerPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.rgb(120, 125, 135)
            textSize = 9.5f
            textAlign = Paint.Align.RIGHT
        }

        fun startNewPage() {
            page?.let { current ->
                current.canvas.drawText("$pageNum", pageWidth - marginX, pageHeight - 28f, footerPaint)
                doc.finishPage(current)
            }
            pageNum += 1
            page = doc.startPage(PdfDocument.PageInfo.Builder(pageWidth, pageHeight, pageNum).create())
            y = marginTop
        }

        fun drawWrapped(
            text: String,
            textSizeSp: Float,
            colorInt: Int,
            bold: Boolean = false,
            indentPx: Float = 0f,
            spaceBefore: Float = 0f,
            spaceAfter: Float = 8f,
        ) {
            val tp = TextPaint(Paint.ANTI_ALIAS_FLAG).apply {
                textSize = textSizeSp
                color = colorInt
                typeface = if (bold) Typeface.DEFAULT_BOLD else Typeface.DEFAULT
            }
            val width = (usableWidth - indentPx.toInt()).coerceAtLeast(100)
            val layout = StaticLayout.Builder.obtain(text, 0, text.length, tp, width)
                .setAlignment(Layout.Alignment.ALIGN_NORMAL)
                .setLineSpacing(4f, 1.15f)
                .setIncludePad(false)
                .build()
            if (page == null) startNewPage()
            if (y + spaceBefore + layout.height > maxY && y > marginTop + 10f) {
                startNewPage()
            } else {
                y += spaceBefore
            }
            val canvas = page!!.canvas
            canvas.save()
            canvas.translate(marginX + indentPx, y)
            layout.draw(canvas)
            canvas.restore()
            y += layout.height + spaceAfter
        }

        startNewPage()
        if (!title.isNullOrBlank()) {
            drawWrapped(title.trim(), textSizeSp = 21f, colorInt = Color.rgb(15, 23, 42), bold = true, spaceAfter = 14f)
        }
        val blocks = parseMarkdownBlocks(content)
        for (block in blocks) {
            when (block) {
                is DocBlock.Heading -> {
                    val sz = when (block.level) {
                        1 -> 16f
                        2 -> 13.5f
                        else -> 12f
                    }
                    val col = if (block.level == 1) Color.rgb(29, 78, 216) else Color.rgb(15, 23, 42)
                    drawWrapped(block.text, textSizeSp = sz, colorInt = col, bold = true, spaceBefore = 8f, spaceAfter = 6f)
                }
                is DocBlock.Paragraph -> {
                    drawWrapped(block.text, textSizeSp = 11f, colorInt = Color.rgb(30, 41, 59), spaceAfter = 8f)
                }
                is DocBlock.Bullets -> {
                    for (item in block.items) {
                        drawWrapped("•  $item", textSizeSp = 11f, colorInt = Color.rgb(30, 41, 59), indentPx = 12f, spaceAfter = 5f)
                    }
                }
                is DocBlock.Quote -> {
                    drawWrapped("▎ ${block.text}", textSizeSp = 10.5f, colorInt = Color.rgb(71, 85, 105), indentPx = 10f, spaceBefore = 4f, spaceAfter = 8f)
                }
                is DocBlock.Table -> {
                    for ((rIdx, row) in block.rows.withIndex()) {
                        drawWrapped(
                            row.joinToString("   |   "),
                            textSizeSp = 10.5f,
                            colorInt = if (rIdx == 0) Color.rgb(30, 58, 138) else Color.rgb(30, 41, 59),
                            bold = rIdx == 0,
                            spaceAfter = 4f,
                        )
                    }
                }
            }
        }

        page?.let { current ->
            current.canvas.drawText("$pageNum", pageWidth - marginX, pageHeight - 28f, footerPaint)
            doc.finishPage(current)
        }
        val out = ByteArrayOutputStream()
        doc.writeTo(out)
        doc.close()
        return out.toByteArray()
    }
}
