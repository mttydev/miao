package dev.miao.app.ui

import androidx.compose.foundation.BorderStroke
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Surface
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import dev.miao.app.KeepAlive
import dev.miao.app.R

/**
 * Background survival reminder for Chinese vendor ROMs that kill background
 * connections aggressively after the screen locks.
 */
@Composable
fun KeepAliveBanner(
    activity: androidx.activity.ComponentActivity,
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val palette = LocalMiaoPalette.current
    Surface(
        shape = RoundedCornerShape(14.dp),
        color = palette.cardBackground,
        border = BorderStroke(0.75.dp, palette.hairline),
        modifier = modifier
            .fillMaxWidth()
            .statusBarsPadding()
            .padding(horizontal = 12.dp, vertical = 6.dp),
    ) {
        Column(Modifier.padding(start = 14.dp, top = 10.dp, end = 8.dp, bottom = 4.dp)) {
            Text(
                stringResource(R.string.keepalive_title),
                fontSize = 13.5.sp,
                fontWeight = FontWeight.SemiBold,
                color = palette.primaryText,
            )
            Text(
                stringResource(R.string.keepalive_body),
                fontSize = 12.sp,
                lineHeight = 17.sp,
                color = palette.secondaryText,
                modifier = Modifier.padding(top = 2.dp),
            )
            Row(
                Modifier.fillMaxWidth(),
                horizontalArrangement = Arrangement.End,
                verticalAlignment = Alignment.CenterVertically,
            ) {
                TextButton(onClick = {
                    KeepAlive.dismiss(activity)
                    onDismiss()
                }) {
                    Text(stringResource(R.string.keepalive_later), fontSize = 12.5.sp, color = palette.secondaryText)
                }
                TextButton(onClick = { KeepAlive.openVendorSettings(activity) }) {
                    Text(stringResource(R.string.keepalive_vendor), fontSize = 12.5.sp, color = palette.accent)
                }
                TextButton(onClick = { KeepAlive.requestExemption(activity) }) {
                    Text(stringResource(R.string.keepalive_allow), fontSize = 12.5.sp, fontWeight = FontWeight.SemiBold, color = palette.accent)
                }
            }
        }
    }
}
