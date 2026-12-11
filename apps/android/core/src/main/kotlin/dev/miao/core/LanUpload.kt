package dev.miao.core

import java.net.URI

/**
 * Candidate selection for direct LAN streaming uploads negotiated via `session.upload`.
 * Filters out non-HTTP(S) URLs, loopback addresses, and common container/VM bridge subnets
 * so phones do not waste probe time on unreachable virtual interfaces.
 */
object LanUpload {
    data class Candidate(val uploadUrl: String, val healthUrl: String)

    fun isVirtualBridgeHost(host: String): Boolean {
        val h = host.trim().lowercase()
        if (h.isEmpty() || h == "localhost" || h == "127.0.0.1" || h == "::1") return true
        // Docker / WSL / Hyper-V / VMware / VirtualBox / link-local ranges commonly advertised by hosts
        if (h.startsWith("169.254.")) return true
        if (h.startsWith("172.")) {
            val second = h.split('.').getOrNull(1)?.toIntOrNull()
            if (second != null && second in 16..31) return true
        }
        if (h.startsWith("198.18.") || h.startsWith("198.19.")) return true
        if (h.startsWith("100.64.")) return true
        return false
    }

    fun selectCandidates(rawUrls: List<String>): List<Candidate> {
        val seen = linkedSetOf<String>()
        val result = mutableListOf<Candidate>()
        for (raw in rawUrls) {
            val trimmed = raw.trim()
            if (trimmed.isEmpty() || !seen.add(trimmed)) continue
            val uri = runCatching { URI(trimmed) }.getOrNull() ?: continue
            val scheme = uri.scheme?.lowercase() ?: continue
            if (scheme != "http" && scheme != "https") continue
            val host = uri.host ?: continue
            if (isVirtualBridgeHost(host)) continue
            val portPart = if (uri.port != -1) ":${uri.port}" else ""
            val health = "$scheme://$host$portPart/health"
            result += Candidate(uploadUrl = trimmed, healthUrl = health)
        }
        return result
    }

    /**
     * Clamp relay chunk sizes so base64url + JSON RPC wrapper always fits safely inside
     * `SecureChannel`'s 128 KiB plaintext frame ceiling.
     */
    const val DEFAULT_RELAY_CHUNK_BYTES = 48 * 1024
    const val MAX_RELAY_CHUNK_BYTES = 64 * 1024
    const val FOREGROUND_DIRECT_UPLOAD_MAX_BYTES = 10L * 1024L * 1024L

    fun clampRelayChunkSize(requested: Int?): Int {
        val value = requested ?: DEFAULT_RELAY_CHUNK_BYTES
        return value.coerceIn(8 * 1024, MAX_RELAY_CHUNK_BYTES)
    }
}
