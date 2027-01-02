package dev.miao.app.local

import dev.miao.app.decodeStandardBase64OrNull
import dev.miao.core.CanonicalJson
import dev.miao.core.JsonValue
import java.io.IOException
import java.util.Locale
import java.util.concurrent.TimeUnit
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
import okhttp3.ConnectionPool
import okhttp3.FormBody
import okhttp3.MediaType.Companion.toMediaType
import okhttp3.OkHttpClient
import okhttp3.Request
import okhttp3.RequestBody.Companion.toRequestBody

data class LocalOAuthDevicePrompt(
    val kind: LocalProvider.AuthKind,
    val verificationURL: String,
    val userCode: String,
    val deviceCode: String,
    val intervalSeconds: Long,
)

data class LocalOAuthResult(
    val accessToken: String,
    val refreshToken: String,
    val expiresAt: Long,
    val accountID: String,
    val projectID: String = "",
    val models: List<String> = emptyList(),
    val modelNames: Map<String, String> = emptyMap(),
    val modelReasoningEfforts: Map<String, List<String>> = emptyMap(),
)

data class CodexModelsResult(
    val ids: List<String>,
    val names: Map<String, String>,
    val efforts: Map<String, List<String>>,
)

class LocalOAuthException(val text: String, val retryable: Boolean = false) : Exception(text)

object LocalOAuthClient {
    private const val GITHUB_CLIENT_ID = "Ov23li8tweQw6odWQebz"
    private const val OPENAI_CLIENT_ID = "app_EMoamEEZ73f0CkXaXp7hrann"
    private const val OPENAI_ISSUER = "https://auth.openai.com"

    const val COMMAND_CODE_STUDIO_AUTH_URL = "https://commandcode.ai/studio/auth/cli"
    const val COMMAND_CODE_API_BASE = "https://api.commandcode.ai"
    const val COMMAND_CODE_CLI_VERSION = "1.74.1"

    private val jsonMediaType = "application/json; charset=utf-8".toMediaType()
    private val http: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(20, TimeUnit.SECONDS)
            .readTimeout(25, TimeUnit.SECONDS)
            .writeTimeout(20, TimeUnit.SECONDS)
            .build()
    }

    // Dedicated client with zero idle connection reuse and generous read budget so
    // OAuth token refresh never collides with a stale pooled socket across proxies/NATs.
    private val refreshHttp: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(25, TimeUnit.SECONDS)
            .readTimeout(45, TimeUnit.SECONDS)
            .writeTimeout(25, TimeUnit.SECONDS)
            .connectionPool(ConnectionPool(0, 1, TimeUnit.SECONDS))
            .retryOnConnectionFailure(true)
            .build()
    }

    // -------------------------------------------------------------------------
    // Live Model Catalog (https://mtty.dev/models/api.json)
    // -------------------------------------------------------------------------

    suspend fun fetchMttyModelCatalog(providerIDs: Set<String>): Map<String, List<LocalCatalogModel>>? =
        withContext(Dispatchers.IO) {
            val req = Request.Builder()
                .url("https://mtty.dev/models/api.json")
                .get()
                .header("User-Agent", "miao/android")
                .header("Accept", "application/json")
                .build()
            val bodyBytes = runCatching {
                http.newCall(req).execute().use { resp ->
                    if (!resp.isSuccessful) return@use null
                    resp.body?.bytes()
                }
            }.getOrNull() ?: return@withContext null

            val root = runCatching { CanonicalJson.parse(bodyBytes) as? JsonValue.Obj }.getOrNull() ?: return@withContext null
            val result = linkedMapOf<String, List<LocalCatalogModel>>()
            for (pid in providerIDs) {
                val providerObj = root[pid] as? JsonValue.Obj ?: continue
                val modelsMap = providerObj["models"] as? JsonValue.Obj ?: continue
                val entries = mutableListOf<LocalCatalogModel>()
                for ((modelID, rawValue) in modelsMap.entries) {
                    val info = rawValue as? JsonValue.Obj ?: continue
                    if (info["status"]?.string == "deprecated") continue
                    if (modelID.endsWith("-healthcare") || modelID == "gpt-5-chat-latest") continue
                    val name = info["name"]?.string?.trim().orEmpty()
                    val releaseDate = info["release_date"]?.string.orEmpty()
                    entries += LocalCatalogModel(
                        id = modelID,
                        name = name.ifEmpty { LocalPresets.fallbackDisplayName(modelID) },
                        releaseDate = releaseDate,
                    )
                }
                entries.sortWith(compareByDescending<LocalCatalogModel> { it.releaseDate }.thenByDescending { it.id })
                if (entries.isNotEmpty()) {
                    result[pid] = entries.take(40)
                }
            }
            if (result.isEmpty()) null else result
        }

    // -------------------------------------------------------------------------
    // Device Flow (GitHub Copilot & OpenAI ChatGPT)
    // -------------------------------------------------------------------------

    suspend fun startDeviceAuth(kind: LocalProvider.AuthKind): LocalOAuthDevicePrompt = withContext(Dispatchers.IO) {
        when (kind) {
            LocalProvider.AuthKind.GithubCopilotOAuth -> {
                val payload = CanonicalJson.encodeBytes(
                    JsonValue.obj(
                        "client_id" to JsonValue.of(GITHUB_CLIENT_ID),
                        "scope" to JsonValue.of("read:user"),
                    ),
                )
                val req = Request.Builder()
                    .url("https://github.com/login/device/code")
                    .post(payload.toRequestBody(jsonMediaType))
                    .header("Accept", "application/json")
                    .header("User-Agent", "miao/android")
                    .build()
                val obj = executeJson(req, "无法从 GitHub 获取设备授权码，请检查网络")
                val verificationURL = obj["verification_uri"]?.string
                    ?: throw LocalOAuthException("无法从 GitHub 获取设备授权码，请检查网络")
                val userCode = obj["user_code"]?.string
                    ?: throw LocalOAuthException("无法从 GitHub 获取设备授权码，请检查网络")
                val deviceCode = obj["device_code"]?.string
                    ?: throw LocalOAuthException("无法从 GitHub 获取设备授权码，请检查网络")
                val interval = (obj["interval"]?.long ?: 5L).coerceAtLeast(5L)
                LocalOAuthDevicePrompt(kind, verificationURL, userCode, deviceCode, interval)
            }
            LocalProvider.AuthKind.OpenaiOAuth -> {
                val payload = CanonicalJson.encodeBytes(JsonValue.obj("client_id" to JsonValue.of(OPENAI_CLIENT_ID)))
                val req = Request.Builder()
                    .url("$OPENAI_ISSUER/api/accounts/deviceauth/usercode")
                    .post(payload.toRequestBody(jsonMediaType))
                    .header("Accept", "application/json")
                    .header("User-Agent", "miao/android")
                    .build()
                val obj = executeJson(req, "无法从 OpenAI 获取设备授权码，请检查网络")
                val deviceAuthID = obj["device_auth_id"]?.string
                    ?: throw LocalOAuthException("无法从 OpenAI 获取设备授权码，请检查网络")
                val userCode = obj["user_code"]?.string
                    ?: throw LocalOAuthException("无法从 OpenAI 获取设备授权码，请检查网络")
                val interval = (obj["interval"]?.string?.toLongOrNull() ?: obj["interval"]?.long ?: 5L).coerceAtLeast(5L)
                LocalOAuthDevicePrompt(kind, "$OPENAI_ISSUER/codex/device", userCode, deviceAuthID, interval)
            }
            else -> throw LocalOAuthException("该服务商暂不支持设备码 OAuth 登录")
        }
    }

    suspend fun pollDeviceAuth(prompt: LocalOAuthDevicePrompt): LocalOAuthResult = withContext(Dispatchers.IO) {
        val deadline = System.currentTimeMillis() + 15L * 60L * 1000L
        var interval = prompt.intervalSeconds
        when (prompt.kind) {
            LocalProvider.AuthKind.GithubCopilotOAuth -> {
                while (System.currentTimeMillis() < deadline) {
                    currentCoroutineContext().ensureActive()
                    delay((interval + 2L) * 1000L)
                    val payload = CanonicalJson.encodeBytes(
                        JsonValue.obj(
                            "client_id" to JsonValue.of(GITHUB_CLIENT_ID),
                            "device_code" to JsonValue.of(prompt.deviceCode),
                            "grant_type" to JsonValue.of("urn:ietf:params:oauth:grant-type:device_code"),
                        ),
                    )
                    val req = Request.Builder()
                        .url("https://github.com/login/oauth/access_token")
                        .post(payload.toRequestBody(jsonMediaType))
                        .header("Accept", "application/json")
                        .header("User-Agent", "miao/android")
                        .build()
                    val obj = runCatching { executeJson(req, "") }.getOrNull() ?: continue
                    val access = obj["access_token"]?.string
                    if (!access.isNullOrEmpty()) {
                        val copilot = fetchCopilotModels(access)
                        return@withContext LocalOAuthResult(
                            accessToken = access,
                            refreshToken = access,
                            expiresAt = 0L,
                            accountID = "",
                            models = copilot.ids,
                            modelNames = copilot.names,
                            modelReasoningEfforts = copilot.efforts,
                        )
                    }
                    when (val err = obj["error"]?.string.orEmpty()) {
                        "authorization_pending" -> continue
                        "slow_down" -> {
                            val next = obj["interval"]?.long ?: 0L
                            interval = maxOf(interval + 5L, next)
                        }
                        "expired_token" -> throw LocalOAuthException("授权码已过期，请重新获取")
                        "" -> continue
                        else -> throw LocalOAuthException("授权未通过：$err")
                    }
                }
                throw LocalOAuthException("授权码已过期，请重新获取")
            }
            LocalProvider.AuthKind.OpenaiOAuth -> {
                while (System.currentTimeMillis() < deadline) {
                    currentCoroutineContext().ensureActive()
                    delay((interval + 2L) * 1000L)
                    val payload = CanonicalJson.encodeBytes(
                        JsonValue.obj(
                            "device_auth_id" to JsonValue.of(prompt.deviceCode),
                            "user_code" to JsonValue.of(prompt.userCode),
                        ),
                    )
                    val req = Request.Builder()
                        .url("$OPENAI_ISSUER/api/accounts/deviceauth/token")
                        .post(payload.toRequestBody(jsonMediaType))
                        .header("Accept", "application/json")
                        .header("User-Agent", "miao/android")
                        .build()
                    val responsePair = runCatching {
                        http.newCall(req).execute().use { resp ->
                            resp.code to (resp.body?.bytes() ?: ByteArray(0))
                        }
                    }.getOrNull() ?: continue
                    val (code, bytes) = responsePair
                    if (code == 403 || code == 404) continue
                    if (code in 500..599 || code == 429) continue
                    if (code !in 200..299) throw LocalOAuthException("授权未通过：HTTP $code")
                    val obj = CanonicalJson.parse(bytes)
                    val authCode = obj["authorization_code"]?.string ?: throw LocalOAuthException("缺少 OpenAI authorization_code")
                    val verifier = obj["code_verifier"]?.string ?: throw LocalOAuthException("缺少 OpenAI code_verifier")
                    return@withContext exchangeOpenAICode(authCode, verifier)
                }
                throw LocalOAuthException("授权码已过期，请重新获取")
            }
            else -> throw LocalOAuthException("该服务商暂不支持设备码 OAuth 登录")
        }
    }

    private suspend fun exchangeOpenAICode(code: String, verifier: String): LocalOAuthResult {
        val form = FormBody.Builder()
            .add("grant_type", "authorization_code")
            .add("code", code)
            .add("redirect_uri", "$OPENAI_ISSUER/deviceauth/callback")
            .add("client_id", OPENAI_CLIENT_ID)
            .add("code_verifier", verifier)
            .build()
        val req = Request.Builder()
            .url("$OPENAI_ISSUER/oauth/token")
            .post(form)
            .header("User-Agent", "miao/android")
            .build()
        val obj = executeJson(req, "交换 OpenAI Token 失败")
        val access = obj["access_token"]?.string?.takeIf { it.isNotEmpty() }
            ?: throw LocalOAuthException("交换 OpenAI Token 失败")
        val refresh = obj["refresh_token"]?.string.orEmpty()
        val expiresIn = obj["expires_in"]?.long ?: 3600L
        val idToken = obj["id_token"]?.string.orEmpty()
        val accountID = extractOpenAIAccountID(idToken) ?: extractOpenAIAccountID(access) ?: ""
        val codexModels = fetchOpenAICodexModels(access, accountID)
        val fallback = LocalPresets.named("openai-oauth")?.models ?: listOf("gpt-6.3-astra", "gpt-6.2-sol", "gpt-5.4")
        return LocalOAuthResult(
            accessToken = access,
            refreshToken = refresh,
            expiresAt = (System.currentTimeMillis() / 1000L) + expiresIn,
            accountID = accountID,
            models = if (codexModels.ids.isEmpty()) fallback else codexModels.ids,
            modelNames = codexModels.names,
            modelReasoningEfforts = codexModels.efforts,
        )
    }

    suspend fun refreshOpenAIToken(refreshToken: String, existingAccountID: String): LocalOAuthResult =
        withContext(Dispatchers.IO) {
            val form = FormBody.Builder()
                .add("grant_type", "refresh_token")
                .add("refresh_token", refreshToken)
                .add("client_id", OPENAI_CLIENT_ID)
                .build()
            val req = Request.Builder()
                .url("$OPENAI_ISSUER/oauth/token")
                .post(form)
                .header("User-Agent", "miao/android")
                .build()
            val (code, bytes) = try {
                refreshHttp.newCall(req).execute().use { resp ->
                    resp.code to (resp.body?.bytes() ?: ByteArray(0))
                }
            } catch (io: IOException) {
                throw LocalOAuthException(
                    "网络波动，刷新 OpenAI 授权超时（${io.message ?: "连接中断"}），请稍后重试",
                    retryable = true,
                )
            }
            if (code !in 200..299) {
                if (code == 400 || code == 401) {
                    throw LocalOAuthException("OpenAI 授权已失效，请在「本机配置」重新 OAuth 登录", retryable = false)
                }
                val preview = String(bytes.take(200).toByteArray(), Charsets.UTF_8).trim()
                val detail = if (preview.isEmpty()) "OpenAI 刷新授权暂时失败（HTTP $code），请稍后重试" else "OpenAI 刷新授权暂时失败（HTTP $code）：$preview"
                throw LocalOAuthException(detail, retryable = true)
            }
            val obj = runCatching { CanonicalJson.parse(bytes) }.getOrNull()
                ?: throw LocalOAuthException("OpenAI 授权响应异常，请稍后重试", retryable = true)
            val access = obj["access_token"]?.string?.takeIf { it.isNotEmpty() }
                ?: throw LocalOAuthException("OpenAI 授权响应异常，请稍后重试", retryable = true)
            val nextRefresh = obj["refresh_token"]?.string?.takeIf { it.isNotEmpty() } ?: refreshToken
            val expiresIn = obj["expires_in"]?.long ?: 3600L
            val idToken = obj["id_token"]?.string.orEmpty()
            val accountID = extractOpenAIAccountID(idToken) ?: extractOpenAIAccountID(access) ?: existingAccountID
            LocalOAuthResult(
                accessToken = access,
                refreshToken = nextRefresh,
                expiresAt = (System.currentTimeMillis() / 1000L) + expiresIn,
                accountID = accountID,
            )
        }

    suspend fun fetchOpenAICodexModels(accessToken: String, accountID: String): CodexModelsResult =
        withContext(Dispatchers.IO) {
            val builder = Request.Builder()
                .url("https://chatgpt.com/backend-api/codex/models?client_version=0.100.0")
                .get()
                .header("Authorization", "Bearer $accessToken")
                .header("originator", "miao")
                .header("User-Agent", "miao/android")
            if (accountID.isNotEmpty()) builder.header("ChatGPT-Account-Id", accountID)
            val obj = runCatching { executeJson(builder.build(), "") }.getOrNull()
                ?: return@withContext CodexModelsResult(emptyList(), emptyMap(), emptyMap())
            val rawList = obj["models"]?.array ?: obj["data"]?.array ?: emptyList()
            val seen = LinkedHashSet<String>()
            val ids = mutableListOf<String>()
            val names = linkedMapOf<String, String>()
            val efforts = linkedMapOf<String, List<String>>()
            for (item in rawList) {
                if (item["visibility"]?.string == "hide") continue
                val id = (item["slug"]?.string ?: item["id"]?.string)?.trim().orEmpty()
                if (id.isEmpty()) continue
                if (seen.add(id)) ids += id
                val display = (item["display_name"]?.string ?: item["name"]?.string)?.trim().orEmpty()
                if (display.isNotEmpty()) names[id] = display
                val rawLevelsNode = item["supported_reasoning_levels"]
                if (rawLevelsNode is JsonValue.Arr) {
                    val parsedLevels = rawLevelsNode.values.mapNotNull { entry ->
                        val level = (entry["effort"]?.string ?: entry["id"]?.string ?: entry["level"]?.string ?: entry.string)
                            ?.trim()?.lowercase(Locale.ROOT).orEmpty()
                        level.takeIf { it.isNotEmpty() }
                    }.distinct()
                    efforts[id] = parsedLevels
                }
            }
            CodexModelsResult(ids, names, efforts)
        }

    suspend fun fetchCopilotModels(token: String): CodexModelsResult =
        withContext(Dispatchers.IO) {
            val fallback = LocalPresets.named("github-copilot")?.models ?: listOf("gpt-6.2-sol", "gpt-4.1")
            val req = Request.Builder()
                .url("https://api.githubcopilot.com/models")
                .get()
                .header("Authorization", "Bearer $token")
                .header("X-GitHub-Api-Version", "2026-06-01")
                .header("User-Agent", "miao/android")
                .build()
            val obj = runCatching { executeJson(req, "") }.getOrNull()
                ?: return@withContext CodexModelsResult(fallback, emptyMap(), emptyMap())
            val list = obj["data"]?.array ?: return@withContext CodexModelsResult(fallback, emptyMap(), emptyMap())
            val seen = LinkedHashSet<String>()
            val picked = mutableListOf<String>()
            val names = linkedMapOf<String, String>()
            val efforts = linkedMapOf<String, List<String>>()
            for (item in list) {
                if (item["policy"]?.get("state")?.string?.equals("disabled", ignoreCase = true) == true) continue
                if (item["model_picker_enabled"]?.bool != true) continue
                val id = item["id"]?.string?.trim().orEmpty()
                if (id.isEmpty()) continue
                val endpoints = item["supported_endpoints"]?.array?.mapNotNull { it.string } ?: emptyList()
                if (endpoints.isNotEmpty() && "/chat/completions" !in endpoints) continue
                if (seen.add(id)) picked += id
                val display = item["name"]?.string?.trim().orEmpty()
                if (display.isNotEmpty()) names[id] = display
                val rawEfforts = item["capabilities"]?.get("supports")?.get("reasoning_effort")?.array
                    ?: item["supported_reasoning_levels"]?.array
                val parsed = rawEfforts?.mapNotNull { entry ->
                    val level = (entry["effort"]?.string ?: entry["id"]?.string ?: entry["level"]?.string ?: entry.string)
                        ?.trim()?.lowercase(Locale.ROOT).orEmpty()
                    level.takeIf { it.isNotEmpty() }
                }?.distinct().orEmpty()
                efforts[id] = parsed
            }
            CodexModelsResult(if (picked.isEmpty()) fallback else picked, names, efforts)
        }

    // -------------------------------------------------------------------------
    // Command Code Browser Auth
    // -------------------------------------------------------------------------

    suspend fun completeCommandCodeLogin(rawKey: String): LocalOAuthResult = withContext(Dispatchers.IO) {
        val key = rawKey.trim()
        if (key.isEmpty()) throw LocalOAuthException("请先粘贴 Command Code 授权密钥")
        val req = Request.Builder()
            .url("$COMMAND_CODE_API_BASE/alpha/whoami")
            .get()
            .header("Accept", "application/json")
            .header("Authorization", "Bearer $key")
            .header("x-command-code-version", COMMAND_CODE_CLI_VERSION)
            .build()
        val obj = executeJson(req, "Command Code 密钥验证失败，请确认已复制完整密钥")
        if (obj["success"]?.bool != true) {
            throw LocalOAuthException("Command Code 密钥验证失败，请确认已复制完整密钥")
        }
        val user = obj["user"]
        val accountID = user?.get("email")?.string ?: user?.get("userName")?.string ?: ""
        val fetched = fetchCommandCodeModels(key)
        LocalOAuthResult(
            accessToken = key,
            refreshToken = key,
            expiresAt = 0L,
            accountID = accountID,
            models = fetched.ids,
            modelNames = fetched.names,
            modelReasoningEfforts = fetched.efforts,
        )
    }

    suspend fun fetchCommandCodeModels(apiKey: String): CodexModelsResult =
        withContext(Dispatchers.IO) {
            val req = Request.Builder()
                .url("$COMMAND_CODE_API_BASE/provider/v1/models")
                .get()
                .header("Accept", "application/json")
                .header("Authorization", "Bearer $apiKey")
                .header("x-command-code-version", COMMAND_CODE_CLI_VERSION)
                .build()
            val obj = runCatching { executeJson(req, "") }.getOrNull()
                ?: return@withContext CodexModelsResult(emptyList(), emptyMap(), emptyMap())
            val list = obj["data"]?.array ?: return@withContext CodexModelsResult(emptyList(), emptyMap(), emptyMap())
            val seen = LinkedHashSet<String>()
            val ids = mutableListOf<String>()
            val names = linkedMapOf<String, String>()
            val efforts = linkedMapOf<String, List<String>>()
            for (item in list) {
                val id = item["id"]?.string?.trim().orEmpty()
                if (id.isEmpty()) continue
                if (seen.add(id)) ids += id
                val display = item["name"]?.string?.trim().orEmpty()
                if (display.isNotEmpty()) names[id] = display
                val rawEffortsNode = item["supported_reasoning_levels"]
                    ?: item["capabilities"]?.get("supports")?.get("reasoning_effort")
                    ?: item["reasoning_efforts"]
                if (rawEffortsNode is JsonValue.Arr) {
                    val parsed = rawEffortsNode.values.mapNotNull { entry ->
                        val level = (entry["effort"]?.string ?: entry["id"]?.string ?: entry["level"]?.string ?: entry.string)
                            ?.trim()?.lowercase(Locale.ROOT).orEmpty()
                        level.takeIf { it.isNotEmpty() }
                    }.distinct()
                    efforts[id] = parsed
                }
            }
            CodexModelsResult(ids, names, efforts)
        }

    // -------------------------------------------------------------------------
    // Helpers
    // -------------------------------------------------------------------------

    private fun executeJson(req: Request, errorPrefix: String): JsonValue {
        http.newCall(req).execute().use { resp ->
            val bytes = resp.body?.bytes() ?: ByteArray(0)
            if (!resp.isSuccessful) {
                throw LocalOAuthException(if (errorPrefix.isNotEmpty()) "$errorPrefix (HTTP ${resp.code})" else "HTTP ${resp.code}")
            }
            return runCatching { CanonicalJson.parse(bytes) }.getOrElse {
                throw LocalOAuthException(if (errorPrefix.isNotEmpty()) errorPrefix else "返回格式无效")
            }
        }
    }

    private fun extractOpenAIAccountID(jwt: String): String? {
        val parts = jwt.split('.')
        if (parts.size < 2) return null
        val bytes = decodeStandardBase64OrNull(parts[1]) ?: return null
        val claims = runCatching { CanonicalJson.parse(bytes) }.getOrNull() ?: return null
        claims["chatgpt_account_id"]?.string?.takeIf { it.isNotEmpty() }?.let { return it }
        claims["https://api.openai.com/auth"]?.get("chatgpt_account_id")?.string?.takeIf { it.isNotEmpty() }?.let { return it }
        claims["organizations"]?.array?.firstOrNull()?.get("id")?.string?.takeIf { it.isNotEmpty() }?.let { return it }
        return null
    }
}
