package dev.miao.core

import java.net.URI
import java.net.URLEncoder
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.delay
import kotlinx.coroutines.withContext
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody
import okhttp3.Response

interface CredentialStorage {
    fun load(): String?
    fun save(credential: String)
    fun remove()
}

class InMemoryCredentialStorage(private var credential: String? = null) : CredentialStorage {
    override fun load(): String? = credential
    override fun save(credential: String) {
        this.credential = credential
    }

    override fun remove() {
        credential = null
    }
}

data class HubDirectoryHost(
    val hostID: String,
    val name: String,
    val publicKey: String,
    val createdAt: Long,
    val revokedAt: Long?,
    val online: Boolean,
    val runtimeID: String?,
) {
    val id: String get() = hostID + ":" + (runtimeID ?: "offline")

    companion object {
        fun fromJson(value: JsonValue): HubDirectoryHost {
            val online = value["online"]?.bool ?: false
            val runtimeID = value["runtimeID"]?.string
            if (!online && runtimeID != null) throw HubAccountException(HubAccountException.Kind.MALFORMED)
            return HubDirectoryHost(
                hostID = value["hostID"]?.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED),
                name = value["name"]?.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED),
                publicKey = value["publicKey"]?.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED),
                createdAt = value["createdAt"]?.long ?: 0,
                revokedAt = value["revokedAt"]?.takeUnless { it == JsonValue.Null }?.long,
                online = online,
                runtimeID = runtimeID,
            )
        }
    }
}

data class MiaoWalletSnapshot(
    val providerId: String,
    val displayName: String,
    val baseUrl: String,
    val apiType: String,
    val apiKey: String,
    val models: List<String>,
    val userName: String,
    val currency: String,
    val used: Double,
    val limit: Double?,
    val topupUrl: String,
) {
    val remaining: Double?
        get() = limit?.takeIf { it.isFinite() && it >= 0.0 }?.let { maxOf(0.0, it - maxOf(0.0, used)) }

    val usedFraction: Float?
        get() = limit?.takeIf { it.isFinite() && it > 0.0 }?.let { (maxOf(0.0, used) / it).toFloat().coerceIn(0f, 1f) }

    val currencySymbol: String
        get() = when (currency.trim().uppercase()) {
            "CNY", "RMB", "" -> "¥"
            "EUR" -> "€"
            "USD" -> "$"
            else -> "${currency.trim().uppercase()} "
        }

    val headlineLabel: String
        get() = if (remaining != null) "可用余额" else "累计已用"

    val formattedHeadlineAmount: String
        get() = formatAmount(remaining ?: maxOf(0.0, used), currencySymbol)

    val detailSummary: String
        get() {
            val lim = limit?.takeIf { it.isFinite() && it >= 0.0 }
            return if (lim != null) {
                "已用 ${formatAmount(maxOf(0.0, used), currencySymbol)} / 总额度 ${formatAmount(lim, currencySymbol)}"
            } else {
                "按量计费 · 免配 API Key"
            }
        }

    companion object {
        private fun formatAmount(value: Double, symbol: String): String {
            val safe = if (value.isFinite()) maxOf(0.0, value) else 0.0
            return if (safe > 0.0 && safe < 0.01) {
                String.format(java.util.Locale.US, "%s%.4f", symbol, safe)
            } else {
                String.format(java.util.Locale.US, "%s%.2f", symbol, safe)
            }
        }

        fun fromJson(value: JsonValue): MiaoWalletSnapshot {
            val apiKey = value["apiKey"]?.string?.trim().orEmpty()
            if (apiKey.isEmpty()) throw HubAccountException(HubAccountException.Kind.MALFORMED)
            val wallet = value["wallet"]
            val models = (value["models"]?.array ?: emptyList())
                .mapNotNull { it.string?.trim()?.takeIf(String::isNotEmpty) }
            return MiaoWalletSnapshot(
                providerId = value["providerId"]?.string?.trim().orEmpty().ifEmpty { "miao-cn" },
                displayName = value["displayName"]?.string?.trim().orEmpty().ifEmpty { "miao.biz 钱包" },
                baseUrl = value["baseUrl"]?.string?.trim().orEmpty().ifEmpty { "https://miao.biz/v1" },
                apiType = value["apiType"]?.string?.trim().orEmpty().ifEmpty { "openai" },
                apiKey = apiKey,
                models = models,
                userName = wallet?.get("userName")?.string?.trim().orEmpty().ifEmpty { "miao-user" },
                currency = wallet?.get("currency")?.string?.trim().orEmpty().ifEmpty { "CNY" },
                used = wallet?.get("used")?.number ?: 0.0,
                limit = wallet?.get("limit")?.takeUnless { it == JsonValue.Null }?.number,
                topupUrl = value["topupUrl"]?.string?.trim().orEmpty().ifEmpty { "https://miao.biz/zh/account/topup/" },
            )
        }
    }
}

/**
 * Volcengine Ark / miao.biz peak & off-peak window in Beijing Time (UTC+8).
 * Peak: Mon-Fri 09:00-12:00 and 14:00-18:00 UTC+8 (no public-holiday exemption).
 * Off-peak: all other hours and weekends (50% of peak rate on DeepSeek-V4.1-Flash).
 */
data class MiaoPricingWindow(
    val isPeak: Boolean,
    val shortLabel: String,
    val badgeLabel: String,
    val nextChangeText: String,
    val rateSummary: String,
    val scheduleNote: String,
) {
    companion object {
        fun current(nowMillis: Long = System.currentTimeMillis()): MiaoPricingWindow {
            val cal = java.util.Calendar.getInstance(java.util.TimeZone.getTimeZone("GMT+08:00"))
            cal.timeInMillis = nowMillis
            val weekday = cal.get(java.util.Calendar.DAY_OF_WEEK) // 1 = Sun, 2..6 = Mon..Fri, 7 = Sat
            val hour = cal.get(java.util.Calendar.HOUR_OF_DAY)
            val isWeekday = weekday in java.util.Calendar.MONDAY..java.util.Calendar.FRIDAY
            val isPeak = isWeekday && (hour in 9 until 12 || hour in 14 until 18)

            val nextChangeText = when {
                isWeekday && hour in 9 until 12 -> "12:00 切谷时"
                isWeekday && hour in 14 until 18 -> "18:00 切谷时"
                isWeekday && hour < 9 -> "09:00 切峰时"
                isWeekday && hour in 12 until 14 -> "14:00 切峰时"
                weekday == java.util.Calendar.FRIDAY ||
                    weekday == java.util.Calendar.SATURDAY ||
                    weekday == java.util.Calendar.SUNDAY -> "周一 09:00 切峰时"
                else -> "明日 09:00 切峰时"
            }

            return MiaoPricingWindow(
                isPeak = isPeak,
                shortLabel = if (isPeak) "峰" else "谷",
                badgeLabel = if (isPeak) "峰时" else "谷时·半价",
                nextChangeText = nextChangeText,
                rateSummary = if (isPeak) {
                    "DeepSeek-V4.1-Flash 输入 ¥1.50 / 输出 ¥6.00（7.5折起，每百万 Token）"
                } else {
                    "DeepSeek-V4.1-Flash 输入 ¥0.75 / 输出 ¥3.00（谷时半价，每百万 Token）"
                },
                scheduleNote = "工作日 09:00–12:00、14:00–18:00（北京时间）为峰时，其余时段及周末为谷时。",
            )
        }
    }
}

data class HubChatGroupSync(
    val id: String,
    val name: String,
    val createdAt: Long,
    val updatedAt: Long,
    val deletedAt: Long? = null,
) {
    fun toJson(): JsonValue = JsonValue.obj(
        "id" to JsonValue.of(id.trim().lowercase()),
        "name" to JsonValue.of(name),
        "createdAt" to JsonValue.of(createdAt),
        "updatedAt" to JsonValue.of(updatedAt),
        "deletedAt" to (deletedAt?.let { JsonValue.of(it) } ?: JsonValue.Null),
    )

    companion object {
        fun fromJson(value: JsonValue): HubChatGroupSync? {
            val id = value["id"]?.string?.trim()?.lowercase()?.takeIf(String::isNotEmpty) ?: return null
            val name = value["name"]?.string ?: ""
            val updatedAt = value["updatedAt"]?.long ?: 0L
            val createdAt = value["createdAt"]?.long ?: updatedAt
            val deletedAt = value["deletedAt"]?.takeUnless { it == JsonValue.Null }?.long
            return HubChatGroupSync(
                id = id,
                name = name,
                createdAt = createdAt,
                updatedAt = updatedAt,
                deletedAt = deletedAt,
            )
        }
    }
}

data class HubChatMessageSync(
    val id: String,
    val role: String,
    val text: String,
    val toolName: String? = null,
    val images: List<String> = emptyList(),
    val files: List<String> = emptyList(),
    val fileBlobs: Map<String, String> = emptyMap(),
    val fileRefs: Map<String, String> = emptyMap(),
    val attachmentContext: String? = null,
    val createdAtMs: Long? = null,
) {
    fun toJson(): JsonValue {
        val entries = mutableListOf(
            "id" to JsonValue.of(id.trim().lowercase()),
            "role" to JsonValue.of(role),
            "text" to JsonValue.of(text),
            "toolName" to (toolName?.let { JsonValue.of(it) } ?: JsonValue.Null),
            "images" to JsonValue.Arr(images.map { JsonValue.of(it) }),
            "files" to JsonValue.Arr(files.map { JsonValue.of(it) }),
            "attachmentContext" to (attachmentContext?.let { JsonValue.of(it) } ?: JsonValue.Null),
        )
        if (createdAtMs != null) {
            entries += "createdAtMs" to JsonValue.of(createdAtMs)
        }
        if (fileBlobs.isNotEmpty()) {
            entries += "fileBlobs" to JsonValue.Obj(fileBlobs.mapValues { JsonValue.of(it.value) })
        }
        if (fileRefs.isNotEmpty()) {
            entries += "fileRefs" to JsonValue.Obj(fileRefs.mapValues { JsonValue.of(it.value) })
        }
        return JsonValue.obj(*entries.toTypedArray())
    }

    companion object {
        fun fromJson(value: JsonValue): HubChatMessageSync? {
            val id = value["id"]?.string?.trim()?.lowercase()?.takeIf(String::isNotEmpty) ?: return null
            val role = value["role"]?.string?.trim()?.takeIf(String::isNotEmpty) ?: return null
            val text = value["text"]?.string ?: ""
            val toolName = value["toolName"]?.takeUnless { it == JsonValue.Null }?.string
            val images = (value["images"]?.array ?: emptyList()).mapNotNull { it.string }
            val files = (value["files"]?.array ?: emptyList()).mapNotNull { it.string }
            val fileBlobs = (value["fileBlobs"]?.objectMap ?: emptyMap())
                .mapNotNull { (k, v) -> v.string?.takeIf(String::isNotEmpty)?.let { k to it } }
                .toMap()
            val fileRefs = (value["fileRefs"]?.objectMap ?: emptyMap())
                .mapNotNull { (k, v) -> v.string?.trim()?.lowercase()?.takeIf(String::isNotEmpty)?.let { k to it } }
                .toMap()
            val attachmentContext = value["attachmentContext"]?.takeUnless { it == JsonValue.Null }?.string
            val createdAtMs = value["createdAtMs"]?.long?.takeIf { it > 0L }
            return HubChatMessageSync(
                id = id,
                role = role,
                text = text,
                toolName = toolName,
                images = images,
                files = files,
                fileBlobs = fileBlobs,
                fileRefs = fileRefs,
                attachmentContext = attachmentContext,
                createdAtMs = createdAtMs,
            )
        }
    }
}

data class HubChatSessionSync(
    val id: String,
    val title: String,
    val groupId: String? = null,
    val createdAt: Long,
    val updatedAt: Long,
    val lastInputAt: Long? = null,
    val archivedAt: Long? = null,
    val deletedAt: Long? = null,
    val messages: List<HubChatMessageSync> = emptyList(),
) {
    fun toJson(): JsonValue = JsonValue.obj(
        "id" to JsonValue.of(id.trim().lowercase()),
        "title" to JsonValue.of(title),
        "groupId" to (groupId?.trim()?.lowercase()?.takeIf(String::isNotEmpty)?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "createdAt" to JsonValue.of(createdAt),
        "updatedAt" to JsonValue.of(updatedAt),
        "lastInputAt" to (lastInputAt?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "archivedAt" to (archivedAt?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "deletedAt" to (deletedAt?.let { JsonValue.of(it) } ?: JsonValue.Null),
        "messages" to JsonValue.Arr(messages.map { it.toJson() }),
    )

    companion object {
        fun fromJson(value: JsonValue): HubChatSessionSync? {
            val id = value["id"]?.string?.trim()?.lowercase()?.takeIf(String::isNotEmpty) ?: return null
            val title = value["title"]?.string ?: ""
            val groupId = (value["groupId"] ?: value["groupID"])?.takeUnless { it == JsonValue.Null }
                ?.string?.trim()?.lowercase()?.takeIf(String::isNotEmpty)
            val updatedAt = value["updatedAt"]?.long ?: 0L
            val createdAt = value["createdAt"]?.long ?: updatedAt
            val lastInputAt = value["lastInputAt"]?.takeUnless { it == JsonValue.Null }?.long
            val archivedAt = value["archivedAt"]?.takeUnless { it == JsonValue.Null }?.long
            val deletedAt = value["deletedAt"]?.takeUnless { it == JsonValue.Null }?.long
            val messages = (value["messages"]?.array ?: emptyList()).mapNotNull { HubChatMessageSync.fromJson(it) }
            return HubChatSessionSync(
                id = id,
                title = title,
                groupId = groupId,
                createdAt = createdAt,
                updatedAt = updatedAt,
                lastInputAt = lastInputAt,
                archivedAt = archivedAt,
                deletedAt = deletedAt,
                messages = messages,
            )
        }
    }
}

data class HubChatSyncResult(
    val serverTime: Long,
    val groups: List<HubChatGroupSync>,
    val sessions: List<HubChatSessionSync>,
) {
    companion object {
        fun fromJson(value: JsonValue): HubChatSyncResult {
            val serverTime = value["serverTime"]?.long ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
            val groups = (value["groups"]?.array ?: emptyList()).mapNotNull { HubChatGroupSync.fromJson(it) }
            val sessions = (value["sessions"]?.array ?: emptyList()).mapNotNull { HubChatSessionSync.fromJson(it) }
            return HubChatSyncResult(serverTime = serverTime, groups = groups, sessions = sessions)
        }
    }
}

class HubAccountException(val kind: Kind, val status: Int = 0) : Exception(kind.name) {
    enum class Kind { INVALID_ENDPOINT, INVALID_CREDENTIALS, AUTHENTICATION_REQUIRED, REJECTED, MALFORMED, SUPERSEDED, STORAGE }
}

/**
 * Account credentials authorize the opaque relay; the Agent's device grant still
 * authorizes every RPC. A generation fences stale responses after a sign-out or a
 * replacement sign-in.
 */
class HubAccount(
    origin: String,
    private val credentialStorage: CredentialStorage,
    private val allowLoopbackHTTP: Boolean = false,
) {
    val origin: String = normalizeOrigin(origin, allowLoopbackHTTP)
    private val mutex = Mutex()
    private var login: String? = null
    private var pendingLogout: String? = null
    private var access: Pair<String, Long>? = null
    private var cachedHosts: Pair<List<HubDirectoryHost>, Long>? = null
    private var generation = 0L
    private var verifiedAccount: Pair<Long, String>? = null

    suspend fun restore(): Boolean = mutex.withLock {
        if (login != null) return true
        val credential = credentialStorage.load() ?: return false
        if (!validCredential(credential)) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        login = credential
        restoredAccessDeadline(credential)?.let { access = credential to it }
        generation += 1
        true
    }

    suspend fun signIn(email: String, password: String) {
        if (email.isEmpty() || email.length > 320 || password.isEmpty() || password.length > 1024) {
            throw HubAccountException(HubAccountException.Kind.INVALID_CREDENTIALS)
        }
        if (pendingLogout != null) signOut()
        val expected = mutex.withLock { generation += 1; generation }
        val body = CanonicalJson.encodeBytes(JsonValue.obj("email" to JsonValue.of(email), "password" to JsonValue.of(password)))
        val response = send("/api/auth/sign-in/email", body = body)
        val credential = response.headers["set-auth-token"] ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (!validCredential(credential)) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (mutex.withLock { generation } != expected) {
            runCatching { send("/api/auth/sign-out", credential = credential, body = "{}".toByteArray()) }
            throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        }
        credentialStorage.save(credential)
        mutex.withLock {
            login = credential
            access = null
        }
    }

    suspend fun oauthAuthorizeURL(provider: String, callbackURL: String): String {
        if (provider != "github" && provider != "google") throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT)
        val body = CanonicalJson.encodeBytes(
            JsonValue.obj("provider" to JsonValue.of(provider), "callbackURL" to JsonValue.of(callbackURL)),
        )
        val response = send("/api/auth/sign-in/social", body = body, retryable = true)
        val url = response.json()["url"]?.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (!url.startsWith("https://")) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        return url
    }

    suspend fun signInWithOAuth(code: String) {
        if (code.isEmpty() || code.length > 512) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (pendingLogout != null) signOut()
        val expected = mutex.withLock { generation += 1; generation }
        val body = CanonicalJson.encodeBytes(
            JsonValue.obj("code" to JsonValue.of(code), "client" to JsonValue.of("android")),
        )
        val response = send("/api/auth/exchange", body = body, retryTransportOnly = true)
        val token = response.json()["token"]?.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        if (!validCredential(token)) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        credentialStorage.save(token)
        mutex.withLock {
            login = token
            access = token to accessDeadline(token)
        }
    }

    suspend fun signInWithPhone(phone: String, password: String) {
        val cleanPhone = phone.trim()
        if (cleanPhone.isEmpty() || cleanPhone.length > 32 || password.isEmpty() || password.length > 1024) {
            throw HubAccountException(HubAccountException.Kind.INVALID_CREDENTIALS)
        }
        if (pendingLogout != null) signOut()
        val expected = mutex.withLock { generation += 1; generation }
        val body = CanonicalJson.encodeBytes(
            JsonValue.obj(
                "phone" to JsonValue.of(cleanPhone),
                "password" to JsonValue.of(password),
                "client" to JsonValue.of("android"),
            ),
        )
        val response = send("/api/auth/phone/login-password", body = body)
        val token = response.json()["token"]?.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        if (!validCredential(token)) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        credentialStorage.save(token)
        mutex.withLock {
            login = token
            access = token to accessDeadline(token)
        }
    }

    suspend fun fetchMiaoWallet(deviceName: String = "android"): MiaoWalletSnapshot? {
        val walletOrigin = walletOriginForHub(origin) ?: return null
        val expected = mutex.withLock { generation }
        val token = bearer()
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val cleanDevice = deviceName.trim().ifEmpty { "android" }
        val body = CanonicalJson.encodeBytes(JsonValue.obj("deviceName" to JsonValue.of(cleanDevice)))
        val request = Request.Builder()
            .url("$walletOrigin/portal/api/client-key")
            .header("Authorization", "Bearer $token")
            .header("Accept", "application/json")
            .header("Content-Type", "application/json")
            .post(body.toRequestBody("application/json".toMediaType()))
            .build()
        val response = withContext(Dispatchers.IO) { client.newCall(request).execute() }
        return response.use { value ->
            val bytes = value.body?.bytes() ?: ByteArray(0)
            if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
            if (value.code !in 200..299) {
                if (value.code == 401) throw HubAccountException(HubAccountException.Kind.AUTHENTICATION_REQUIRED, value.code)
                throw HubAccountException(HubAccountException.Kind.REJECTED, value.code)
            }
            if (bytes.size > 128 * 1024) throw HubAccountException(HubAccountException.Kind.MALFORMED)
            val parsed = runCatching { CanonicalJson.parse(bytes) }
                .getOrElse { throw HubAccountException(HubAccountException.Kind.MALFORMED) }
            MiaoWalletSnapshot.fromJson(parsed)
        }
    }

    suspend fun bearer(): String {
        access?.let { (value, until) -> if (System.currentTimeMillis() < until) return value }
        val credential = mutex.withLock { login } ?: throw HubAccountException(HubAccountException.Kind.AUTHENTICATION_REQUIRED)
        val expected = mutex.withLock { generation }
        val response = try {
            send("/api/auth/token", credential = credential)
        } catch (error: HubAccountException) {
            if (error.kind == HubAccountException.Kind.AUTHENTICATION_REQUIRED && mutex.withLock { generation } == expected) clear()
            throw error
        }
        val token = response.json()["token"]?.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (mutex.withLock { generation } != expected || mutex.withLock { login } != credential) {
            throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        }
        if (!validCredential(token) || token.count { it == '.' } != 2) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        mutex.withLock {
            access = token to accessDeadline(token)
            if (credential.count { it == '.' } == 2) {
                login = token
                credentialStorage.save(token)
            }
        }
        return token
    }

    suspend fun cachedOrFreshHosts(maxAgeMs: Long = 15_000L): List<HubDirectoryHost> {
        val now = System.currentTimeMillis()
        mutex.withLock { cachedHosts }?.let { (items, fetchedAt) ->
            if (now - fetchedAt in 0..maxAgeMs) return items
        }
        return hosts()
    }

    suspend fun syncChatHistory(
        since: Long,
        groups: List<HubChatGroupSync>,
        sessions: List<HubChatSessionSync>,
    ): HubChatSyncResult? {
        val expected = mutex.withLock { generation }
        val token = bearer()
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val body = CanonicalJson.encodeBytes(
            JsonValue.obj(
                "since" to JsonValue.of(maxOf(0L, since)),
                "groups" to JsonValue.Arr(groups.map { it.toJson() }),
                "sessions" to JsonValue.Arr(sessions.map { it.toJson() }),
            ),
        )
        val response = try {
            send(
                "/api/hub/chat/sync",
                credential = token,
                body = body,
                retryable = true,
                maxResponseBytes = 8 * 1024 * 1024,
            )
        } catch (error: HubAccountException) {
            if (error.kind == HubAccountException.Kind.REJECTED && error.status == 404) return null
            throw error
        }
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        return HubChatSyncResult.fromJson(response.json())
    }

    suspend fun existingChatFiles(hashes: List<String>): Set<String> {
        val clean = hashes.map { it.trim().lowercase() }.filter { it.length == 64 }.distinct().take(200)
        if (clean.isEmpty()) return emptySet()
        val expected = mutex.withLock { generation }
        val token = bearer()
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val body = CanonicalJson.encodeBytes(
            JsonValue.obj("hashes" to JsonValue.Arr(clean.map { JsonValue.of(it) })),
        )
        val response = try {
            send(
                "/api/hub/chat/files/exists",
                credential = token,
                body = body,
                retryable = true,
                maxResponseBytes = 128 * 1024,
            )
        } catch (error: HubAccountException) {
            if (error.kind == HubAccountException.Kind.REJECTED && error.status == 404) return emptySet()
            throw error
        }
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val parsed = runCatching { response.json() }.getOrNull() ?: return emptySet()
        return (parsed["present"]?.array ?: emptyList())
            .mapNotNull { it.string?.trim()?.lowercase()?.takeIf { s -> s.length == 64 } }
            .toSet()
    }

    suspend fun uploadChatFile(
        sha256: String,
        name: String,
        mimeType: String,
        data: ByteArray,
    ): Boolean {
        val cleanSha = sha256.trim().lowercase()
        if (cleanSha.length != 64 || data.isEmpty() || data.size > 25 * 1024 * 1024) return false
        val expected = mutex.withLock { generation }
        val token = bearer()
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val safeMime = mimeType.trim().ifEmpty { "application/octet-stream" }
        return try {
            send(
                "/api/hub/chat/files/$cleanSha",
                credential = token,
                body = data,
                query = listOf("name" to name.take(200), "mime" to safeMime),
                method = "PUT",
                retryable = true,
                maxResponseBytes = 64 * 1024,
                contentType = safeMime,
            )
            true
        } catch (error: HubAccountException) {
            if (error.kind == HubAccountException.Kind.REJECTED && error.status in setOf(404, 413, 429)) {
                false
            } else {
                throw error
            }
        }
    }

    suspend fun downloadChatFile(sha256: String): ByteArray? {
        val cleanSha = sha256.trim().lowercase()
        if (cleanSha.length != 64) return null
        val expected = mutex.withLock { generation }
        val token = bearer()
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        return try {
            val response = send(
                "/api/hub/chat/files/$cleanSha",
                credential = token,
                method = "GET",
                retryable = true,
                maxResponseBytes = 26 * 1024 * 1024,
                accept = "*/*",
            )
            if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
            response.body.takeIf { it.isNotEmpty() }
        } catch (error: HubAccountException) {
            if (error.kind == HubAccountException.Kind.REJECTED && error.status == 404) null else throw error
        }
    }

    suspend fun hosts(): List<HubDirectoryHost> {
        val expected = mutex.withLock { generation }
        val token = bearer()
        val response = send("/api/hub/hosts", credential = token, retryable = true)
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val data = response.json()["data"]?.array ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        val hosts = data.map { HubDirectoryHost.fromJson(it) }
        if (hosts.size > 64 || hosts.map { it.id }.toSet().size != hosts.size) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        for (host in hosts) {
            if (!Regex("^[A-Za-z0-9_-]{16,128}$").matches(host.hostID)) throw HubAccountException(HubAccountException.Kind.MALFORMED)
            if (host.name.isEmpty() || host.name.length > 512) throw HubAccountException(HubAccountException.Kind.MALFORMED)
            val key = BinaryEncoding.decodeOrNull(host.publicKey, 65) ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
            runCatching { Crypto.pointOf(key) }.getOrElse { throw HubAccountException(HubAccountException.Kind.MALFORMED) }
            host.runtimeID?.let {
                runCatching { RemoteTarget(host.hostID, it).validate() }
                    .getOrElse { throw HubAccountException(HubAccountException.Kind.MALFORMED) }
            }
        }
        mutex.withLock { cachedHosts = hosts to System.currentTimeMillis() }
        return hosts
    }

    /** Account identity comes from authenticated metadata, not JWT claims or a device request. */
    suspend fun authenticatedAccountID(): String {
        val expected = mutex.withLock { generation }
        verifiedAccount?.let { (current, id) -> if (current == expected) return id }
        bearer()
        val credential = mutex.withLock { login } ?: throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val response = send("/api/auth/get-session", credential = credential)
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val id = response.json()["user"]?.get("id")?.string?.takeIf { Regex("^[A-Za-z0-9_-]{16,128}$").matches(it) }
            ?: throw HubAccountException(HubAccountException.Kind.AUTHENTICATION_REQUIRED)
        mutex.withLock { verifiedAccount = expected to id }
        return id
    }

    suspend fun enrollmentContext(): Pair<Long, String> {
        val expected = mutex.withLock { generation }
        val id = authenticatedAccountID()
        requireGeneration(expected)
        return expected to id
    }

    suspend fun requireGeneration(expected: Long) {
        val current = mutex.withLock { generation to login }
        if (current.first != expected || current.second == null) {
            throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        }
    }

    suspend fun roster(): SignedAccountRoster? {
        val expected = mutex.withLock { generation }
        val accountID = authenticatedAccountID()
        val token = bearer()
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val response = send("/api/hub/roster", credential = token)
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        return SignedAccountRoster.hubRecord(response.body, accountID)
    }

    suspend fun publishRoster(roster: SignedAccountRoster): SignedAccountRoster {
        val expected = mutex.withLock { generation }
        val accountID = authenticatedAccountID()
        if (roster.roster.accountID != accountID) throw AccountRosterException(AccountRosterException.Reason.ACCOUNT_MISMATCH)
        val digest = roster.fingerprint()
        val token = bearer()
        val body = CanonicalJson.encodeBytes(
            JsonValue.obj(
                "sequence" to JsonValue.of(roster.roster.sequence),
                "payload" to roster.roster.toJson(),
                "signature" to JsonValue.of(roster.signature),
                "digest" to JsonValue.of(digest),
            ),
        )
        val response = send("/api/hub/roster", credential = token, body = body, method = "PUT")
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val published = SignedAccountRoster.hubRecord(response.body, accountID)
            ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (published.fingerprint() != digest) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        return published
    }

    suspend fun pushRegistrationAvailable(requireDelivery: Boolean = false): Boolean {
        val expected = mutex.withLock { generation }
        val token = bearer()
        val response = send("/api/hub/version", credential = token)
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val value = response.json()
        val protocol = value["protocol"]?.long ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        val capabilities = (value["capabilities"]?.array ?: throw HubAccountException(HubAccountException.Kind.MALFORMED))
            .map { it.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED) }
        if (protocol != 1L || capabilities.size > 32 || capabilities.any { it.length > 128 }) {
            throw HubAccountException(HubAccountException.Kind.MALFORMED)
        }
        return capabilities.contains("push-registration") && (!requireDelivery || capabilities.contains("push-delivery"))
    }

    suspend fun registerPush(deviceID: String, token: String, environment: String): Pair<Long, String> {
        if (environment != "sandbox" && environment != "production") throw HubAccountException(HubAccountException.Kind.MALFORMED)
        val expected = mutex.withLock { generation }
        val bearer = bearer()
        val body = CanonicalJson.encodeBytes(
            JsonValue.obj(
                "deviceID" to JsonValue.of(deviceID),
                "token" to JsonValue.of(token),
                "environment" to JsonValue.of(environment),
            ),
        )
        val response = send("/api/hub/push/register", credential = bearer, body = body)
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        val value = response.json()
        val registeredAt = value["registeredAt"]?.long ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        val registrationID = value["registrationID"]?.string ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        if (registeredAt < 0 || runCatching { java.util.UUID.fromString(registrationID) }.isFailure) {
            throw HubAccountException(HubAccountException.Kind.MALFORMED)
        }
        return registeredAt to registrationID
    }

    suspend fun pushContext(deviceID: String, signalID: String): HubPushNotice {
        if (!Regex("^[A-Za-z0-9_-]{87}$").matches(deviceID) || !Regex("^[A-Za-z0-9_-]{16,128}$").matches(signalID)) {
            throw HubAccountException(HubAccountException.Kind.MALFORMED)
        }
        val expected = mutex.withLock { generation }
        val token = bearer()
        val response = send(
            "/api/hub/push/context",
            credential = token,
            query = listOf("deviceID" to deviceID, "signalID" to signalID),
        )
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        if (response.body.size > 8192) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        val notice = HubPushNotice.fromJson(response.json())
        if (notice.binding.deviceID != deviceID || notice.binding.signalID != signalID) {
            throw HubAccountException(HubAccountException.Kind.MALFORMED)
        }
        return notice
    }

    suspend fun revokeHost(hostID: String) {
        if (!Regex("^[A-Za-z0-9_-]{16,128}$").matches(hostID)) {
            throw HubAccountException(HubAccountException.Kind.MALFORMED)
        }
        val expected = mutex.withLock { generation }
        val token = bearer()
        val response = send("/api/hub/hosts/$hostID/revoke", credential = token, body = "{}".toByteArray())
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        if (response.json()["revoked"]?.bool != true) throw HubAccountException(HubAccountException.Kind.MALFORMED)
        mutex.withLock { cachedHosts = null }
    }

    suspend fun revokePush(deviceID: String) {
        val key = BinaryEncoding.decodeOrNull(deviceID, 65) ?: throw HubAccountException(HubAccountException.Kind.MALFORMED)
        runCatching { Crypto.pointOf(key) }.getOrElse { throw HubAccountException(HubAccountException.Kind.MALFORMED) }
        val expected = mutex.withLock { generation }
        val token = bearer()
        val body = CanonicalJson.encodeBytes(JsonValue.obj("deviceID" to JsonValue.of(deviceID)))
        val response = send("/api/hub/push/revoke", credential = token, body = body)
        if (mutex.withLock { generation } != expected) throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        if (response.json()["revoked"]?.bool != true) throw HubAccountException(HubAccountException.Kind.MALFORMED)
    }

    suspend fun signOut() {
        val credential = mutex.withLock { login ?: pendingLogout }
        clear()
        mutex.withLock { pendingLogout = credential }
        if (credential == null) return
        try {
            send("/api/auth/sign-out", credential = credential, body = "{}".toByteArray())
        } catch (_: HubAccountException) {
        }
        mutex.withLock { if (pendingLogout == credential) pendingLogout = null }
    }

    suspend fun close() {
        mutex.withLock {
            generation += 1
            login = null
            pendingLogout = null
            access = null
        }
    }

    /** Directory discovery can replace an execution instance, never the pinned identity or grant. */
    suspend fun refreshedHost(host: ApprovedHost): ApprovedHost {
        requireOrigin(host.hubURL)
        val current = hosts().firstOrNull {
            it.hostID == host.target.hostID && it.runtimeID == host.target.runtimeID
        } ?: throw AuthorizationBlockedException()
        if (current.revokedAt != null || current.publicKey != host.publicKey) throw AuthorizationBlockedException()
        val runtimeID = current.runtimeID ?: throw RemoteRPCException.Disconnected()
        if (!current.online) throw RemoteRPCException.Disconnected()
        return host.copy(target = RemoteTarget(host.target.hostID, runtimeID))
    }

    suspend fun relayAuthorization(hubURL: String, hostID: String, runtimeID: String?): String {
        requireOrigin(hubURL)
        runCatching { RemoteTarget(hostID, runtimeID ?: hostID).validate() }.getOrElse { throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT) }
        val expected = mutex.withLock { generation }
        val token = bearer()
        if (mutex.withLock { generation } != expected || mutex.withLock { login } == null) {
            throw HubAccountException(HubAccountException.Kind.SUPERSEDED)
        }
        return token
    }

    private fun requireOrigin(hubURL: String) {
        val supplied = try {
            URI(hubURL)
        } catch (_: Exception) {
            throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT)
        }
        val canonical = URI(origin)
        if (
            supplied.userInfo != null || supplied.rawQuery != null || supplied.rawFragment != null ||
            !(supplied.rawPath.isNullOrEmpty() || supplied.rawPath == "/") ||
            supplied.scheme?.lowercase() != canonical.scheme?.lowercase() ||
            supplied.host?.lowercase() != canonical.host?.lowercase() ||
            effectivePort(supplied) != effectivePort(canonical)
        ) {
            throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT)
        }
    }

    private fun effectivePort(uri: URI): Int =
        if (uri.port != -1) uri.port else if (uri.scheme?.lowercase() == "https") 443 else 80

    private class HttpResponse(val status: Int, val body: ByteArray, val headers: Map<String, String>) {
        fun json(): JsonValue = try {
            CanonicalJson.parse(body)
        } catch (_: JsonParseException) {
            throw HubAccountException(HubAccountException.Kind.MALFORMED)
        }
    }

    private suspend fun send(
        path: String,
        credential: String? = null,
        body: ByteArray? = null,
        query: List<Pair<String, String>> = emptyList(),
        method: String? = null,
        retryable: Boolean = false,
        retryTransportOnly: Boolean = false,
        maxResponseBytes: Int = 128 * 1024,
        contentType: String = "application/json",
        accept: String = "application/json",
    ): HttpResponse {
        val url = buildString {
            append(origin)
            append(path)
            if (query.isNotEmpty()) {
                append('?')
                query.forEachIndexed { index, (key, value) ->
                    if (index > 0) append('&')
                    append(URLEncoder.encode(key, "UTF-8"))
                    append('=')
                    append(URLEncoder.encode(value, "UTF-8"))
                }
            }
        }
        val resolvedMethod = method ?: if (body == null) "GET" else "POST"
        val request = Request.Builder().url(url).apply {
            method(resolvedMethod, body?.toRequestBody(contentType.toMediaType()))
            header("Origin", origin)
            header("Accept", accept)
            credential?.let { header("Authorization", "Bearer $it") }
        }.build()
        val canRetryHTTP = retryable || resolvedMethod == "GET"
        val canRetryTransport = canRetryHTTP || retryTransportOnly
        val maxAttempts = if (canRetryTransport) 3 else 1
        var lastError: Throwable? = null
        for (attempt in 0 until maxAttempts) {
            try {
                val response = withContext(Dispatchers.IO) { client.newCall(request).execute() }
                response.use { value ->
                    val bytes = value.body?.bytes() ?: ByteArray(0)
                    if (bytes.size > maxResponseBytes) throw HubAccountException(HubAccountException.Kind.MALFORMED)
                    val headers = buildMap {
                        for (name in listOf("set-auth-token")) value.header(name)?.let { put(name, it) }
                    }
                    if (value.code !in 200..299) {
                        // Match iOS HubAccount: only HTTP 401 means the session is invalid;
                        // 403 (e.g. WAF/transient policy) must never wipe stored login credentials.
                        if (value.code == 401) {
                            throw HubAccountException(HubAccountException.Kind.AUTHENTICATION_REQUIRED, value.code)
                        }
                        if (canRetryHTTP && value.code in 500..599 && attempt + 1 < maxAttempts) {
                            lastError = HubAccountException(HubAccountException.Kind.REJECTED, value.code)
                        } else {
                            throw HubAccountException(HubAccountException.Kind.REJECTED, value.code)
                        }
                    } else {
                        return HttpResponse(value.code, bytes, headers)
                    }
                }
            } catch (error: java.io.IOException) {
                lastError = error
                if (!canRetryTransport || attempt + 1 >= maxAttempts) throw error
            }
            delay(if (attempt == 0) 500L else 1200L)
        }
        throw lastError ?: HubAccountException(HubAccountException.Kind.REJECTED, 503)
    }

    private suspend fun clear() {
        mutex.withLock {
            generation += 1
            login = null
            access = null
            cachedHosts = null
        }
        credentialStorage.remove()
    }

    companion object {
        private val client: OkHttpClient by lazy {
            OkHttpClient.Builder()
                .followRedirects(false)
                .followSslRedirects(false)
                .connectTimeout(15, TimeUnit.SECONDS)
                .readTimeout(30, TimeUnit.SECONDS)
                .writeTimeout(30, TimeUnit.SECONDS)
                .build()
        }

        fun walletOriginForHub(hubOrigin: String): String? {
            val lower = hubOrigin.trim().lowercase()
            return if (lower.contains("miao.biz")) "https://miao.biz" else null
        }

        private fun normalizeOrigin(origin: String, allowLoopbackHTTP: Boolean): String {
            val uri = try {
                URI(origin)
            } catch (_: Exception) {
                throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT)
            }
            val scheme = uri.scheme?.lowercase() ?: throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT)
            val host = uri.host?.lowercase() ?: throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT)
            val local = allowLoopbackHTTP && scheme == "http" && host in setOf("localhost", "127.0.0.1", "::1", "[::1]")
            if (scheme != "https" && !local) throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT)
            if (
                uri.userInfo != null || uri.rawQuery != null || uri.rawFragment != null ||
                !(uri.rawPath.isNullOrEmpty() || uri.rawPath == "/") ||
                host.isEmpty() || uri.port !in -1..65535 || uri.port == 0
            ) {
                throw HubAccountException(HubAccountException.Kind.INVALID_ENDPOINT)
            }
            val port = when {
                uri.port == -1 -> ""
                scheme == "https" && uri.port == 443 -> ""
                scheme == "http" && uri.port == 80 -> ""
                else -> ":" + uri.port
            }
            return "$scheme://$host$port"
        }

        private fun validCredential(value: String): Boolean =
            value.isNotEmpty() && value.length <= 8192 && value.all { it.code in 33..126 }

        private fun jwtExpiryMs(token: String): Long? {
            val parts = token.split('.')
            if (parts.size != 3) return null
            val payload = runCatching { java.util.Base64.getUrlDecoder().decode(parts[1]) }.getOrNull() ?: return null
            val expSeconds = runCatching { CanonicalJson.parse(payload)["exp"]?.long }.getOrNull() ?: return null
            return expSeconds * 1000L
        }

        private fun accessDeadline(token: String, nowMs: Long = System.currentTimeMillis()): Long {
            val fallback = nowMs + 600_000L
            val expMs = jwtExpiryMs(token) ?: return fallback
            val remaining = expMs - nowMs
            val margin = (remaining / 10L).coerceIn(300_000L, 24L * 60L * 60L * 1000L)
            val refreshAt = expMs - margin
            if (refreshAt <= nowMs + 60_000L) return fallback
            return minOf(refreshAt, nowMs + 24L * 60L * 60L * 1000L)
        }

        private fun restoredAccessDeadline(token: String, nowMs: Long = System.currentTimeMillis()): Long? {
            val expMs = jwtExpiryMs(token) ?: return null
            val remaining = expMs - nowMs
            val dayMs = 24L * 60L * 60L * 1000L
            if (remaining <= dayMs) return null
            if (remaining > 29L * dayMs) return accessDeadline(token, nowMs)
            return nowMs + 30_000L
        }
    }
}
