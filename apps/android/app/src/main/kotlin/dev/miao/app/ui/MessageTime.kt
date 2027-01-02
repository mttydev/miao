package dev.miao.app.ui

import java.text.SimpleDateFormat
import java.util.Calendar
import java.util.Date
import java.util.Locale

/**
 * Compact per-message clock, matching desktop `createTimeFormatter().compact`:
 * same day `HH:mm`, same year `MM/dd HH:mm`, otherwise `yyyy/MM/dd HH:mm`.
 */
object MessageTime {
    fun compact(ms: Long?, now: Long = System.currentTimeMillis()): String? {
        if (ms == null || ms <= 0L) return null
        val messageCal = calendar(ms)
        val nowCal = calendar(now)
        val sameYear = messageCal.get(Calendar.YEAR) == nowCal.get(Calendar.YEAR)
        val sameDay = sameYear && messageCal.get(Calendar.DAY_OF_YEAR) == nowCal.get(Calendar.DAY_OF_YEAR)
        val pattern = when {
            sameDay -> "HH:mm"
            sameYear -> "MM/dd HH:mm"
            else -> "yyyy/MM/dd HH:mm"
        }
        return SimpleDateFormat(pattern, Locale.getDefault()).format(Date(ms))
    }

    private fun calendar(ms: Long): Calendar = Calendar.getInstance().apply { timeInMillis = ms }
}
