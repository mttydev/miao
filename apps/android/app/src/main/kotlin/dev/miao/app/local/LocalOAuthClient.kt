package dev.miao.app.local

import dev.miao.core.BinaryEncoding
import dev.miao.core.CanonicalJson
import dev.miao.core.JsonValue
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.net.URI
import java.net.URLDecoder
import java.net.URLEncoder
import java.security.MessageDigest
import java.security.SecureRandom
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.delay
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.withContext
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

data class LocalGoogleOAuthPrompt(
    val authorizeURL: String,
    val verifier: String,
    val state: String,
    val clientID: String,
    val clientSecret: String,
)

data class LocalOAuthResult(
    val accessToken: String,
    val refreshToken: String,
    val expiresAt: Long,
    val accountID: String,
    val projectID: String = "",
    val models: List<String> = emptyList(),
    val modelNames: Map<String, String> = emptyMap(),
)

class LocalOAuthException(val text: String) : Exception(text)

object LocalOAuthClient {
    private const val GITHUB_CLIENT_ID = "Ov23li8tweQw6odWQebz"
    private const val OPENAI_CLIENT_ID = "app_EMoamEEZ73f0CkXaXp7hrann"
    private const val OPENAI_ISSUER = "https://auth.openai.com"

    const val GOOGLE_CLOUDCODE_BASE_URL = "https://daily-cloudcode-pa.googleapis.com"
    const val GOOGLE_USER_AGENT = "antigravity/hub/2.24.0 (aidev_client; os_type=android; arch=arm64; cl=1000335682)"
    private const val GOOGLE_AUTHORIZE_URL = "https://accounts.google.com/o/oauth2/v2/auth"
    private const val GOOGLE_TOKEN_URL = "https://oauth2.googleapis.com/token"
    private const val GOOGLE_REDIRECT_URI = "http://localhost:51121/oauth-callback"
    private const val GOOGLE_PINNED_CONSTANTS_URL =
        "https://raw.githubusercontent.com/NoeFabris/opencode-antigravity-auth/f212f7eb01aa904b5985895cf93f6d3074c5bc6d/src/constants.ts"
    private const val GOOGLE_PINNED_CONSTANTS_SHA256 =
        "45672aacd293ff3b06be701865bc724a2bc7a619276ed2b04c13c9cfe4b32a2f"
    private val GOOGLE_SCOPES = listOf(
        "https://www.googleapis.com/auth/cloud-platform",
        "https://www.googleapis.com/auth/userinfo.email",
        "https://www.googleapis.com/auth/userinfo.profile",
        "https://www.googleapis.com/auth/cclog",
        "https://www.googleapis.com/auth/experimentsandconfigs",
    )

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
                        val (ids, names) = fetchCopilotModels(access)
                        return@withContext LocalOAuthResult(
                            accessToken = access,
                            refreshToken = access,
                            expiresAt = 0L,
                            accountID = "",
                            models = ids,
                            modelNames = names,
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
                    val (code, bytes) = http.newCall(req).execute().use { resp ->
                        resp.code to (resp.body?.bytes() ?: ByteArray(0))
                    }
                    if (code == 403 || code == 404) continue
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
        val (ids, names) = fetchOpenAICodexModels(access, accountID)
        val fallback = LocalPresets.named("openai-oauth")?.models ?: listOf("gpt-6.3-astra", "gpt-6.2-sol", "gpt-5.4")
        return LocalOAuthResult(
            accessToken = access,
            refreshToken = refresh,
            expiresAt = (System.currentTimeMillis() / 1000L) + expiresIn,
            accountID = accountID,
            models = if (ids.isEmpty()) fallback else ids,
            modelNames = names,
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
            val obj = executeJson(req, "OpenAI 授权已失效，请在「本机配置」重新 OAuth 登录")
            val access = obj["access_token"]?.string?.takeIf { it.isNotEmpty() }
                ?: throw LocalOAuthException("OpenAI 授权已失效，请在「本机配置」重新 OAuth 登录")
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

    suspend fun fetchOpenAICodexModels(accessToken: String, accountID: String): Pair<List<String>, Map<String, String>> =
        withContext(Dispatchers.IO) {
            val builder = Request.Builder()
                .url("https://chatgpt.com/backend-api/codex/models?client_version=0.100.0")
                .get()
                .header("Authorization", "Bearer $accessToken")
                .header("originator", "miao")
                .header("User-Agent", "miao/android")
            if (accountID.isNotEmpty()) builder.header("ChatGPT-Account-Id", accountID)
            val obj = runCatching { executeJson(builder.build(), "") }.getOrNull() ?: return@withContext emptyList<String>() to emptyMap()
            val rawList = obj["models"]?.array ?: obj["data"]?.array ?: emptyList()
            val seen = LinkedHashSet<String>()
            val ids = mutableListOf<String>()
            val names = linkedMapOf<String, String>()
            for (item in rawList) {
                if (item["visibility"]?.string == "hide") continue
                val id = (item["slug"]?.string ?: item["id"]?.string)?.trim().orEmpty()
                if (id.isEmpty()) continue
                if (seen.add(id)) ids += id
                val display = (item["display_name"]?.string ?: item["name"]?.string)?.trim().orEmpty()
                if (display.isNotEmpty()) names[id] = display
            }
            ids to names
        }

    suspend fun fetchCopilotModels(token: String): Pair<List<String>, Map<String, String>> =
        withContext(Dispatchers.IO) {
            val fallback = LocalPresets.named("github-copilot")?.models ?: listOf("gpt-6.2-sol", "gpt-4.1")
            val req = Request.Builder()
                .url("https://api.githubcopilot.com/models")
                .get()
                .header("Authorization", "Bearer $token")
                .header("X-GitHub-Api-Version", "2026-06-01")
                .header("User-Agent", "miao/android")
                .build()
            val obj = runCatching { executeJson(req, "") }.getOrNull() ?: return@withContext fallback to emptyMap()
            val list = obj["data"]?.array ?: return@withContext fallback to emptyMap()
            val seen = LinkedHashSet<String>()
            val picked = mutableListOf<String>()
            val names = linkedMapOf<String, String>()
            for (item in list) {
                if (item["model_picker_enabled"]?.bool != true) continue
                val id = item["id"]?.string?.trim().orEmpty()
                if (id.isEmpty()) continue
                val endpoints = item["supported_endpoints"]?.array?.mapNotNull { it.string } ?: emptyList()
                if (endpoints.isNotEmpty() && "/chat/completions" !in endpoints) continue
                if (seen.add(id)) picked += id
                val display = item["name"]?.string?.trim().orEmpty()
                if (display.isNotEmpty()) names[id] = display
            }
            (if (picked.isEmpty()) fallback else picked) to names
        }

    // -------------------------------------------------------------------------
    // Google Personal Account OAuth (PKCE + localhost:51121 auto-capture)
    // -------------------------------------------------------------------------

    private suspend fun resolveGoogleClientIdentifiers(): Pair<String, String> = withContext(Dispatchers.IO) {
        val req = Request.Builder().url(GOOGLE_PINNED_CONSTANTS_URL).get().build()
        val data = http.newCall(req).execute().use { resp ->
            if (!resp.isSuccessful) throw LocalOAuthException("无法获取 Google OAuth 客户端参数，请检查网络")
            resp.body?.bytes() ?: throw LocalOAuthException("无法获取 Google OAuth 客户端参数")
        }
        val digest = MessageDigest.getInstance("SHA-256").digest(data).joinToString("") { "%02x".format(it) }
        if (digest != GOOGLE_PINNED_CONSTANTS_SHA256) {
            throw LocalOAuthException("Google OAuth 客户端参数校验失败")
        }
        val text = String(data, Charsets.UTF_8)
        fun extract(key: String): String? =
            Regex("""export const $key = "([^"]+)"""").find(text)?.groupValues?.get(1)
        val clientID = extract("ANTIGRAVITY_CLIENT_ID")?.takeIf { it.isNotEmpty() }
            ?: throw LocalOAuthException("无法解析 Google OAuth 客户端参数")
        val clientSecret = extract("ANTIGRAVITY_CLIENT_SECRET")?.takeIf { it.isNotEmpty() }
            ?: throw LocalOAuthException("无法解析 Google OAuth 客户端参数")
        clientID to clientSecret
    }

    suspend fun startGoogleOAuth(): LocalGoogleOAuthPrompt {
        val (clientID, clientSecret) = resolveGoogleClientIdentifiers()
        val verifier = randomBase64Url(32)
        val state = randomBase64Url(32)
        val challenge = base64Url(MessageDigest.getInstance("SHA-256").digest(verifier.toByteArray(Charsets.UTF_8)))
        val params = listOf(
            "client_id" to clientID,
            "redirect_uri" to GOOGLE_REDIRECT_URI,
            "response_type" to "code",
            "scope" to GOOGLE_SCOPES.joinToString(" "),
            "code_challenge" to challenge,
            "code_challenge_method" to "S256",
            "state" to state,
            "access_type" to "offline",
            "prompt" to "consent",
        ).joinToString("&") { (k, v) ->
            "${URLEncoder.encode(k, "UTF-8")}=${URLEncoder.encode(v, "UTF-8")}"
        }
        return LocalGoogleOAuthPrompt(
            authorizeURL = "$GOOGLE_AUTHORIZE_URL?$params",
            verifier = verifier,
            state = state,
            clientID = clientID,
            clientSecret = clientSecret,
        )
    }

    suspend fun completeGoogleOAuth(prompt: LocalGoogleOAuthPrompt, callbackURLString: String): LocalOAuthResult =
        withContext(Dispatchers.IO) {
            var normalized = callbackURLString.trim()
            if (!normalized.contains("://") &&
                (normalized.lowercase().startsWith("localhost") || normalized.startsWith("127.0.0.1"))
            ) {
                normalized = "http://$normalized"
            }
            val uri = runCatching { URI(normalized) }.getOrNull()
                ?: throw LocalOAuthException("请粘贴浏览器地址栏中完整的 localhost 回调链接")
            val queryItems = parseQuery(uri.rawQuery.orEmpty())
            val err = queryItems["error"]
            if (!err.isNullOrEmpty()) throw LocalOAuthException("授权未通过：$err")
            if (queryItems["state"] != prompt.state) {
                throw LocalOAuthException("回调链接中的 state 不匹配，请重新发起 Google 授权")
            }
            val code = queryItems["code"]?.takeIf { it.isNotEmpty() }
                ?: throw LocalOAuthException("回调链接中缺少授权 code")

            val form = FormBody.Builder()
                .add("grant_type", "authorization_code")
                .add("code", code)
                .add("code_verifier", prompt.verifier)
                .add("redirect_uri", GOOGLE_REDIRECT_URI)
                .add("client_id", prompt.clientID)
                .add("client_secret", prompt.clientSecret)
                .build()
            val req = Request.Builder().url(GOOGLE_TOKEN_URL).post(form).build()
            val obj = executeJson(req, "交换 Google Token 失败")
            val access = obj["access_token"]?.string?.takeIf { it.isNotEmpty() }
                ?: throw LocalOAuthException("交换 Google Token 失败")
            val refresh = obj["refresh_token"]?.string?.takeIf { it.isNotEmpty() }
                ?: throw LocalOAuthException("Google 未返回离线刷新令牌，请重新授权并同意权限")
            val expiresIn = obj["expires_in"]?.long ?: 3600L
            val projectID = fetchGoogleProjectID(access)
            val (ids, names) = fetchGoogleAvailableModels(access, projectID)
            if (ids.isEmpty()) throw LocalOAuthException("当前 Google 账号暂无可用的 Gemini 个人模型服务额度")
            LocalOAuthResult(
                accessToken = access,
                refreshToken = refresh,
                expiresAt = (System.currentTimeMillis() / 1000L) + expiresIn,
                accountID = "",
                projectID = projectID,
                models = ids,
                modelNames = names,
            )
        }

    suspend fun refreshGoogleToken(refreshToken: String): LocalOAuthResult = withContext(Dispatchers.IO) {
        val (clientID, clientSecret) = resolveGoogleClientIdentifiers()
        val form = FormBody.Builder()
            .add("grant_type", "refresh_token")
            .add("refresh_token", refreshToken)
            .add("client_id", clientID)
            .add("client_secret", clientSecret)
            .build()
        val req = Request.Builder().url(GOOGLE_TOKEN_URL).post(form).build()
        val obj = executeJson(req, "Google 授权已失效，请在「本机配置」重新 OAuth 登录")
        val access = obj["access_token"]?.string?.takeIf { it.isNotEmpty() }
            ?: throw LocalOAuthException("Google 授权已失效，请在「本机配置」重新 OAuth 登录")
        val nextRefresh = obj["refresh_token"]?.string?.takeIf { it.isNotEmpty() } ?: refreshToken
        val expiresIn = obj["expires_in"]?.long ?: 3600L
        LocalOAuthResult(
            accessToken = access,
            refreshToken = nextRefresh,
            expiresAt = (System.currentTimeMillis() / 1000L) + expiresIn,
            accountID = "",
        )
    }

    private fun googleInternalRequest(accessToken: String, operation: String, body: JsonValue): JsonValue {
        val req = Request.Builder()
            .url("$GOOGLE_CLOUDCODE_BASE_URL/v1internal:$operation")
            .post(CanonicalJson.encodeBytes(body).toRequestBody(jsonMediaType))
            .header("Authorization", "Bearer $accessToken")
            .header("User-Agent", GOOGLE_USER_AGENT)
            .build()
        return executeJson(req, "Google $operation 失败")
    }

    suspend fun fetchGoogleProjectID(accessToken: String): String = withContext(Dispatchers.IO) {
        val metadata = JsonValue.obj("ideType" to JsonValue.of("ANTIGRAVITY"))
        val loaded = googleInternalRequest(accessToken, "loadCodeAssist", JsonValue.obj("metadata" to metadata))
        fun extractProject(v: JsonValue?): String? =
            v?.string?.takeIf { it.isNotEmpty() } ?: v?.get("id")?.string?.takeIf { it.isNotEmpty() }
        extractProject(loaded["cloudaicompanionProject"])?.let { return@withContext it }
        val tiers = loaded["allowedTiers"]?.array ?: emptyList()
        val defaultTier = tiers.firstOrNull { it["isDefault"]?.bool == true }
        val tierID = defaultTier?.get("id")?.string
            ?: throw LocalOAuthException("该 Google 账号暂未开通个人模型服务权限")
        val onboardBody = JsonValue.obj("tierId" to JsonValue.of(tierID), "metadata" to metadata)
        repeat(10) {
            currentCoroutineContext().ensureActive()
            val onboarded = googleInternalRequest(accessToken, "onboardUser", onboardBody)
            if (onboarded["done"]?.bool == true) {
                extractProject(onboarded["response"]?.get("cloudaicompanionProject"))?.let { return@withContext it }
            }
            delay(1000L)
        }
        throw LocalOAuthException("Google 账号初始化超时，请稍后重试")
    }

    suspend fun fetchGoogleAvailableModels(accessToken: String, projectID: String): Pair<List<String>, Map<String, String>> =
        withContext(Dispatchers.IO) {
            val obj = googleInternalRequest(accessToken, "fetchAvailableModels", JsonValue.obj("project" to JsonValue.of(projectID)))
            val modelsMap = obj["models"] as? JsonValue.Obj ?: return@withContext emptyList<String>() to emptyMap()
            val ids = mutableListOf<String>()
            val names = linkedMapOf<String, String>()
            for ((modelID, raw) in modelsMap.entries) {
                if (!modelID.startsWith("gemini-")) continue
                val info = raw as? JsonValue.Obj ?: continue
                if (info["disabled"]?.bool == true) continue
                if (info["selectable"]?.bool == false) continue
                ids += modelID
                val display = (info["displayName"]?.string ?: info["name"]?.string)?.trim().orEmpty()
                if (display.isNotEmpty()) names[modelID] = display
            }
            ids.sortDescending()
            ids to names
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
        val (ids, names) = fetchCommandCodeModels(key)
        LocalOAuthResult(
            accessToken = key,
            refreshToken = key,
            expiresAt = 0L,
            accountID = accountID,
            models = ids,
            modelNames = names,
        )
    }

    suspend fun fetchCommandCodeModels(apiKey: String): Pair<List<String>, Map<String, String>> =
        withContext(Dispatchers.IO) {
            val req = Request.Builder()
                .url("$COMMAND_CODE_API_BASE/provider/v1/models")
                .get()
                .header("Accept", "application/json")
                .header("Authorization", "Bearer $apiKey")
                .header("x-command-code-version", COMMAND_CODE_CLI_VERSION)
                .build()
            val obj = runCatching { executeJson(req, "") }.getOrNull() ?: return@withContext emptyList<String>() to emptyMap()
            val list = obj["data"]?.array ?: return@withContext emptyList<String>() to emptyMap()
            val seen = LinkedHashSet<String>()
            val ids = mutableListOf<String>()
            val names = linkedMapOf<String, String>()
            for (item in list) {
                val id = item["id"]?.string?.trim().orEmpty()
                if (id.isEmpty()) continue
                if (seen.add(id)) ids += id
                val display = item["name"]?.string?.trim().orEmpty()
                if (display.isNotEmpty()) names[id] = display
            }
            ids to names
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

    private fun randomBase64Url(byteCount: Int): String {
        val bytes = ByteArray(byteCount)
        SecureRandom().nextBytes(bytes)
        return base64Url(bytes)
    }

    private fun base64Url(bytes: ByteArray): String =
        BinaryEncoding.encode(bytes)
            .replace('+', '-')
            .replace('/', '_')
            .trimEnd('=')

    private fun parseQuery(rawQuery: String): Map<String, String> {
        if (rawQuery.isEmpty()) return emptyMap()
        val out = linkedMapOf<String, String>()
        for (pair in rawQuery.split('&')) {
            val idx = pair.indexOf('=')
            if (idx <= 0) continue
            val k = runCatching { URLDecoder.decode(pair.substring(0, idx), "UTF-8") }.getOrDefault(pair.substring(0, idx))
            val v = runCatching { URLDecoder.decode(pair.substring(idx + 1), "UTF-8") }.getOrDefault(pair.substring(idx + 1))
            out[k] = v
        }
        return out
    }

    private fun extractOpenAIAccountID(jwt: String): String? {
        val parts = jwt.split('.')
        if (parts.size < 2) return null
        val b64 = parts[1].replace('-', '+').replace('_', '/').let { s ->
            val pad = (4 - s.length % 4) % 4
            s + "=".repeat(pad)
        }
        val bytes = BinaryEncoding.decodeOrNull(b64, null) ?: return null
        val claims = runCatching { CanonicalJson.parse(bytes) }.getOrNull() ?: return null
        claims["chatgpt_account_id"]?.string?.takeIf { it.isNotEmpty() }?.let { return it }
        claims["https://api.openai.com/auth"]?.get("chatgpt_account_id")?.string?.takeIf { it.isNotEmpty() }?.let { return it }
        claims["organizations"]?.array?.firstOrNull()?.get("id")?.string?.takeIf { it.isNotEmpty() }?.let { return it }
        return null
    }
}

/**
 * Ephemeral in-app loopback HTTP listener (`127.0.0.1:51121`) so browser OAuth
 * redirects to `http://localhost:51121/oauth-callback` are captured automatically
 * with zero copy-pasting (matching iOS LocalOAuthLoopbackServer).
 */
class LocalOAuthLoopbackServer {
    private var socket: ServerSocket? = null
    private var thread: Thread? = null
    private val delivered = AtomicBoolean(false)

    fun start(
        port: Int = 51121,
        callbackPath: String = "/oauth-callback",
        onCallback: (String) -> Unit,
    ): Boolean {
        stop()
        val server = runCatching {
            ServerSocket(port, 8, InetAddress.getByName("127.0.0.1")).apply { reuseAddress = true }
        }.getOrNull() ?: return false
        delivered.set(false)
        socket = server
        thread = Thread({
            while (!server.isClosed) {
                val client = runCatching { server.accept() }.getOrNull() ?: break
                handleClient(client, port, callbackPath, onCallback, server)
            }
        }, "miao-oauth-loopback").apply {
            isDaemon = true
            start()
        }
        return true
    }

    fun stop() {
        runCatching { socket?.close() }
        socket = null
        thread = null
    }

    private fun handleClient(
        client: Socket,
        port: Int,
        callbackPath: String,
        onCallback: (String) -> Unit,
        server: ServerSocket,
    ) {
        runCatching {
            client.use { sock ->
                sock.soTimeout = 5000
                val reader = BufferedReader(InputStreamReader(sock.getInputStream(), Charsets.UTF_8))
                val firstLine = reader.readLine() ?: return
                val parts = firstLine.split(' ')
                if (parts.size < 2) return
                val target = parts[1]
                val pathOnly = target.substringBefore('?')
                val out = sock.getOutputStream()
                if (pathOnly != callbackPath) {
                    val notFound = "HTTP/1.1 404 Not Found\r\nContent-Length: 9\r\nConnection: close\r\n\r\nNot Found"
                    out.write(notFound.toByteArray(Charsets.UTF_8))
                    out.flush()
                    return
                }
                val html = """<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>授权已收到</title></head><body style="font-family:sans-serif;text-align:center;padding:48px 20px;color:#111;"><h2>授权成功</h2><p style="color:#555;">请返回 Miao 应用，正在自动完成登录…</p></body></html>"""
                val body = html.toByteArray(Charsets.UTF_8)
                val header = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: ${body.size}\r\nConnection: close\r\n\r\n"
                out.write(header.toByteArray(Charsets.UTF_8))
                out.write(body)
                out.flush()
                if (delivered.compareAndSet(false, true)) {
                    runCatching { server.close() }
                    onCallback("http://localhost:$port$target")
                }
            }
        }
    }
}
