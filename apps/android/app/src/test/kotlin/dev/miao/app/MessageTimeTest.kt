package dev.miao.app

import dev.miao.app.ui.MessageTime
import java.util.Calendar
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertNull

class MessageTimeTest {
    private fun ms(year: Int, month: Int, day: Int, hour: Int, minute: Int): Long =
        Calendar.getInstance().apply {
            clear()
            set(year, month - 1, day, hour, minute, 0)
        }.timeInMillis

    @Test
    fun compactFormatsTodaySameYearAndOlderYears() {
        val now = ms(2027, 1, 2, 18, 40)
        assertEquals("09:30", MessageTime.compact(ms(2027, 1, 2, 9, 30), now = now))
        assertEquals("01/01 23:05", MessageTime.compact(ms(2027, 1, 1, 23, 5), now = now))
        assertEquals("2025/08/09 07:01", MessageTime.compact(ms(2025, 8, 9, 7, 1), now = now))
    }

    @Test
    fun compactRejectsMissingAndNonPositiveTimestamps() {
        assertNull(MessageTime.compact(null))
        assertNull(MessageTime.compact(0L))
        assertNull(MessageTime.compact(-5L))
    }
}
