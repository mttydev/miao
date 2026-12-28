package dev.miao.core

import java.net.URI
import java.util.Locale
import java.util.concurrent.TimeUnit
import kotlin.math.abs
import kotlin.math.roundToInt
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import okhttp3.OkHttpClient
import okhttp3.Request

enum class ProviderBalanceKind {
    MiaoWallet,
    DeepSeek,
    OpenRouter,
    Moonshot,
    SiliconFlow,
    GithubCopilotOAuth,
    OpenaiOAuth,
    CommandCodeOAuth,
    OpenaiApi,
    Volcengine,
    Zhipu,
    DashScope,
    Custom,
}

class ProviderBalanceException(
    val kind: Kind,
    val statusCode: Int? = null,
) : Exception(kind.name) {
    enum class Kind {
        MISSING_CREDENTIALS,
        UNAUTHORIZED,
        HTTP_STATUS,
        MALFORMED,
        UNSUPPORTED,
    }

    val userMessage: String
        get() = when (kind) {
            Kind.MISSING_CREDENTIALS -> "尚未配置有效的 API Key 或 OAuth 登录凭证"
            Kind.UNAUTHORIZED -> "登录凭证已过期或无余额查询权限，请重新登录后重试"
            Kind.HTTP_STATUS -> "服务商返回错误状态（HTTP ${statusCode ?: 0}），请稍后重试或前往官网查看"
            Kind.MALFORMED -> "服务商返回的余额数据格式无法解析，请前往官方控制台查看"
            Kind.UNSUPPORTED -> "该服务商暂不支持通过 API 直查余额，请点击下方入口前往官方控制台查看"
        }
}

data class ProviderBalanceItem(
    val id: String,
    val label: String,
    val value: String,
    val progress: Float? = null,
    val note: String? = null,
)

data class ProviderBalanceSnapshot(
    val kind: ProviderBalanceKind,
    val headlineLabel: String,
    val headlineValue: String,
    val compactBadge: String?,
    val detailSummary: String,
    val usedFraction: Float? = null,
    val items: List<ProviderBalanceItem> = emptyList(),
    val supportsLiveQuery: Boolean,
    val billingUrl: String?,
    val billingButtonTitle: String,
    val fetchedAtMillis: Long = System.currentTimeMillis(),
)

object ProviderBalance {
    private val http: OkHttpClient by lazy {
        OkHttpClient.Builder()
            .connectTimeout(15, TimeUnit.SECONDS)
            .readTimeout(15, TimeUnit.SECONDS)
            .writeTimeout(15, TimeUnit.SECONDS)
            .build()
    }

    fun detectKind(
        authKindWire: String,
        baseUrl: String,
        isManagedMiaoWallet: Boolean = false,
    ): ProviderBalanceKind {
        if (isManagedMiaoWallet) return ProviderBalanceKind.MiaoWallet
        when (authKindWire.trim()) {
            "githubCopilotOAuth" -> return ProviderBalanceKind.GithubCopilotOAuth
            "openaiOAuth" -> return ProviderBalanceKind.OpenaiOAuth
            "commandCodeOAuth" -> return ProviderBalanceKind.CommandCodeOAuth
        }
        val host = normalizedHost(baseUrl)
        return when {
            host == "miao.biz" || host.endsWith(".miao.biz") -> ProviderBalanceKind.MiaoWallet
            host.contains("deepseek.com") -> ProviderBalanceKind.DeepSeek
            host.contains("openrouter.ai") -> ProviderBalanceKind.OpenRouter
            host.contains("moonshot.cn") || host.contains("moonshot.ai") -> ProviderBalanceKind.Moonshot
            host.contains("siliconflow.cn") || host.contains("siliconflow.com") -> ProviderBalanceKind.SiliconFlow
            host.contains("openai.com") -> ProviderBalanceKind.OpenaiApi
            host.contains("volces.com") || host.contains("volcengine.com") -> ProviderBalanceKind.Volcengine
            host.contains("bigmodel.cn") -> ProviderBalanceKind.Zhipu
            host.contains("aliyuncs.com") || host.contains("dashscope") -> ProviderBalanceKind.DashScope
            host.contains("githubcopilot.com") -> ProviderBalanceKind.GithubCopilotOAuth
            host.contains("commandcode.ai") -> ProviderBalanceKind.CommandCodeOAuth
            else -> ProviderBalanceKind.Custom
        }
    }

    fun supportsLiveQuery(kind: ProviderBalanceKind): Boolean = when (kind) {
        ProviderBalanceKind.MiaoWallet,
        ProviderBalanceKind.DeepSeek,
        ProviderBalanceKind.OpenRouter,
        ProviderBalanceKind.Moonshot,
        ProviderBalanceKind.SiliconFlow,
        ProviderBalanceKind.GithubCopilotOAuth,
        ProviderBalanceKind.OpenaiOAuth,
        -> true
        ProviderBalanceKind.CommandCodeOAuth,
        ProviderBalanceKind.OpenaiApi,
        ProviderBalanceKind.Volcengine,
        ProviderBalanceKind.Zhipu,
        ProviderBalanceKind.DashScope,
        ProviderBalanceKind.Custom,
        -> false
    }

    fun billingUrl(
        kind: ProviderBalanceKind,
        baseUrl: String,
        walletTopupUrl: String? = null,
    ): String? = when (kind) {
        ProviderBalanceKind.MiaoWallet ->
            walletTopupUrl?.trim()?.takeIf(String::isNotEmpty) ?: "https://miao.biz/zh/account/topup/"
        ProviderBalanceKind.DeepSeek -> "https://platform.deepseek.com/top_up"
        ProviderBalanceKind.OpenRouter -> "https://openrouter.ai/credits"
        ProviderBalanceKind.Moonshot -> "https://platform.moonshot.cn/console/pay"
        ProviderBalanceKind.SiliconFlow -> "https://cloud.siliconflow.cn/account/ak"
        ProviderBalanceKind.GithubCopilotOAuth -> "https://github.com/settings/copilot/features"
        ProviderBalanceKind.OpenaiOAuth -> "https://chatgpt.com/#settings/Subscription"
        ProviderBalanceKind.CommandCodeOAuth -> "https://commandcode.ai"
        ProviderBalanceKind.OpenaiApi -> "https://platform.openai.com/settings/organization/billing/overview"
        ProviderBalanceKind.Volcengine -> "https://console.volcengine.com/ark/region:ark+cn-beijing/openManagement"
        ProviderBalanceKind.Zhipu -> "https://open.bigmodel.cn/finance-center/finance/overview"
        ProviderBalanceKind.DashScope -> "https://bailian.console.aliyun.com/"
        ProviderBalanceKind.Custom -> originUrl(baseUrl)
    }

    fun billingActionTitle(kind: ProviderBalanceKind): String = when (kind) {
        ProviderBalanceKind.MiaoWallet -> "前往 miao.biz 充值 / 账单"
        ProviderBalanceKind.GithubCopilotOAuth -> "打开 GitHub Copilot 配额页"
        ProviderBalanceKind.OpenaiOAuth -> "打开 ChatGPT 订阅与用量页"
        ProviderBalanceKind.CommandCodeOAuth -> "打开 Command Code 控制台"
        ProviderBalanceKind.Custom -> "打开服务商官网"
        else -> "打开官方余额 / 账单控制台"
    }

    fun fromMiaoWallet(wallet: MiaoWalletSnapshot): ProviderBalanceSnapshot {
        val items = mutableListOf(
            ProviderBalanceItem(
                id = "used",
                label = "累计已用",
                value = formatCurrency(wallet.used, wallet.currency),
            ),
        )
        wallet.limit?.takeIf { it.isFinite() && it >= 0.0 }?.let { lim ->
            items.add(
                ProviderBalanceItem(
                    id = "limit",
                    label = "账户总额度",
                    value = formatCurrency(lim, wallet.currency),
                ),
            )
        }
        items.add(
            ProviderBalanceItem(
                id = "models",
                label = "可用内置模型",
                value = "${wallet.models.size} 个",
            ),
        )
        return ProviderBalanceSnapshot(
            kind = ProviderBalanceKind.MiaoWallet,
            headlineLabel = wallet.headlineLabel,
            headlineValue = wallet.formattedHeadlineAmount,
            compactBadge = wallet.formattedHeadlineAmount,
            detailSummary = wallet.detailSummary,
            usedFraction = wallet.usedFraction,
            items = items,
            supportsLiveQuery = true,
            billingUrl = billingUrl(ProviderBalanceKind.MiaoWallet, wallet.baseUrl, wallet.topupUrl),
            billingButtonTitle = billingActionTitle(ProviderBalanceKind.MiaoWallet),
        )
    }

    fun consoleOnlySnapshot(kind: ProviderBalanceKind, baseUrl: String): ProviderBalanceSnapshot =
        ProviderBalanceSnapshot(
            kind = kind,
            headlineLabel = "官方控制台查看",
            headlineValue = "暂不支持直查",
            compactBadge = null,
            detailSummary = "该服务商未开放第三方客户端余额直查接口，可点击下方按钮直达官方余额与账单页面。",
            usedFraction = null,
            items = emptyList(),
            supportsLiveQuery = false,
            billingUrl = billingUrl(kind, baseUrl),
            billingButtonTitle = billingActionTitle(kind),
        )

    suspend fun fetch(
        kind: ProviderBalanceKind,
        baseUrl: String,
        apiKey: String,
        oauthAccountId: String = "",
        client: OkHttpClient = http,
    ): ProviderBalanceSnapshot = withContext(Dispatchers.IO) {
        if (!supportsLiveQuery(kind) || kind == ProviderBalanceKind.MiaoWallet) {
            return@withContext consoleOnlySnapshot(kind, baseUrl)
        }
        val token = apiKey.trim()
        if (token.isEmpty()) {
            throw ProviderBalanceException(ProviderBalanceException.Kind.MISSING_CREDENTIALS)
        }

        val reqBuilder = Request.Builder().get().header("Accept", "application/json")
        when (kind) {
            ProviderBalanceKind.DeepSeek -> {
                reqBuilder
                    .url("https://api.deepseek.com/user/balance")
                    .header("Authorization", "Bearer $token")
            }
            ProviderBalanceKind.OpenRouter -> {
                reqBuilder
                    .url("https://openrouter.ai/api/v1/credits")
                    .header("Authorization", "Bearer $token")
            }
            ProviderBalanceKind.Moonshot -> {
                val endpoint = if (normalizedHost(baseUrl).contains("moonshot.ai")) {
                    "https://api.moonshot.ai/v1/users/me/balance"
                } else {
                    "https://api.moonshot.cn/v1/users/me/balance"
                }
                reqBuilder.url(endpoint).header("Authorization", "Bearer $token")
            }
            ProviderBalanceKind.SiliconFlow -> {
                val endpoint = if (normalizedHost(baseUrl).contains("siliconflow.com")) {
                    "https://api.siliconflow.com/v1/user/info"
                } else {
                    "https://api.siliconflow.cn/v1/user/info"
                }
                reqBuilder.url(endpoint).header("Authorization", "Bearer $token")
            }
            ProviderBalanceKind.GithubCopilotOAuth -> {
                reqBuilder
                    .url("https://api.github.com/copilot_internal/user")
                    .header("Authorization", "token $token")
                    .header("User-Agent", "miao-android")
            }
            ProviderBalanceKind.OpenaiOAuth -> {
                reqBuilder
                    .url("https://chatgpt.com/backend-api/wham/usage")
                    .header("Authorization", "Bearer $token")
                val account = oauthAccountId.trim()
                if (account.isNotEmpty()) {
                    reqBuilder.header("ChatGPT-Account-Id", account)
                }
            }
            else -> throw ProviderBalanceException(ProviderBalanceException.Kind.UNSUPPORTED)
        }

        val bytes = client.newCall(reqBuilder.build()).execute().use { resp ->
            if (resp.code == 401 || resp.code == 403) {
                throw ProviderBalanceException(ProviderBalanceException.Kind.UNAUTHORIZED, resp.code)
            }
            if (!resp.isSuccessful) {
                throw ProviderBalanceException(ProviderBalanceException.Kind.HTTP_STATUS, resp.code)
            }
            resp.body?.bytes() ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        }

        when (kind) {
            ProviderBalanceKind.DeepSeek -> parseDeepSeek(bytes, baseUrl)
            ProviderBalanceKind.OpenRouter -> parseOpenRouter(bytes, baseUrl)
            ProviderBalanceKind.Moonshot -> parseMoonshot(bytes, baseUrl)
            ProviderBalanceKind.SiliconFlow -> parseSiliconFlow(bytes, baseUrl)
            ProviderBalanceKind.GithubCopilotOAuth -> parseGitHubCopilot(bytes, baseUrl)
            ProviderBalanceKind.OpenaiOAuth -> parseOpenAIChatGPTUsage(bytes, baseUrl)
            else -> throw ProviderBalanceException(ProviderBalanceException.Kind.UNSUPPORTED)
        }
    }

    // -------------------------------------------------------------------------
    // Parsers
    // -------------------------------------------------------------------------

    fun parseDeepSeek(bytes: ByteArray, baseUrl: String = "https://api.deepseek.com/v1"): ProviderBalanceSnapshot {
        val root = parseObj(bytes)
        val infos = root["balance_infos"]?.array
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val isAvailable = root["is_available"]?.bool ?: true
        if (infos.isEmpty()) {
            return ProviderBalanceSnapshot(
                kind = ProviderBalanceKind.DeepSeek,
                headlineLabel = "可用余额",
                headlineValue = if (isAvailable) "¥0.00" else "余额不足",
                compactBadge = "¥0.00",
                detailSummary = if (isAvailable) "当前账户无余额记录" else "当前账户余额不足，请充值后继续使用",
                supportsLiveQuery = true,
                billingUrl = billingUrl(ProviderBalanceKind.DeepSeek, baseUrl),
                billingButtonTitle = billingActionTitle(ProviderBalanceKind.DeepSeek),
            )
        }

        val primary = infos.firstOrNull {
            it["currency"]?.string?.trim()?.uppercase(Locale.US) == "CNY" && (doubleValue(it["total_balance"]) ?: 0.0) > 0.0
        } ?: infos.firstOrNull { (doubleValue(it["total_balance"]) ?: 0.0) > 0.0 } ?: infos.first()

        val currency = primary["currency"]?.string?.trim().orEmpty().ifEmpty { "CNY" }
        val total = doubleValue(primary["total_balance"]) ?: 0.0
        val granted = doubleValue(primary["granted_balance"]) ?: 0.0
        val toppedUp = doubleValue(primary["topped_up_balance"]) ?: 0.0
        val formattedTotal = formatCurrency(total, currency)

        val items = infos.mapIndexed { idx, info ->
            val curr = info["currency"]?.string?.trim().orEmpty().ifEmpty { "CNY" }
            val t = doubleValue(info["total_balance"]) ?: 0.0
            val g = doubleValue(info["granted_balance"]) ?: 0.0
            val top = doubleValue(info["topped_up_balance"]) ?: 0.0
            ProviderBalanceItem(
                id = "ds-$idx-$curr",
                label = "${curr.uppercase(Locale.US)} 余额",
                value = formatCurrency(t, curr),
                note = "充值 ${formatCurrency(top, curr)} · 赠金 ${formatCurrency(g, curr)}",
            )
        }

        val detail = if (isAvailable) {
            "充值 ${formatCurrency(toppedUp, currency)} · 赠金 ${formatCurrency(granted, currency)}"
        } else {
            "余额已耗尽 · 充值 ${formatCurrency(toppedUp, currency)}"
        }
        return ProviderBalanceSnapshot(
            kind = ProviderBalanceKind.DeepSeek,
            headlineLabel = if (isAvailable) "可用余额" else "余额不足",
            headlineValue = formattedTotal,
            compactBadge = formattedTotal,
            detailSummary = detail,
            items = items,
            supportsLiveQuery = true,
            billingUrl = billingUrl(ProviderBalanceKind.DeepSeek, baseUrl),
            billingButtonTitle = billingActionTitle(ProviderBalanceKind.DeepSeek),
        )
    }

    fun parseOpenRouter(bytes: ByteArray, baseUrl: String = "https://openrouter.ai/api/v1"): ProviderBalanceSnapshot {
        val root = parseObj(bytes)
        val payload = root["data"] as? JsonValue.Obj
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val totalCredits = doubleValue(payload["total_credits"])
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val totalUsage = doubleValue(payload["total_usage"])
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val remaining = maxOf(0.0, totalCredits - totalUsage)
        val fraction = if (totalCredits > 0.0) (totalUsage / totalCredits).toFloat().coerceIn(0f, 1f) else null
        val formattedRemaining = formatCurrency(remaining, "USD")
        val items = listOf(
            ProviderBalanceItem(id = "or-used", label = "累计已用", value = formatCurrency(totalUsage, "USD")),
            ProviderBalanceItem(id = "or-total", label = "累计充值额度", value = formatCurrency(totalCredits, "USD")),
        )
        return ProviderBalanceSnapshot(
            kind = ProviderBalanceKind.OpenRouter,
            headlineLabel = "剩余额度",
            headlineValue = formattedRemaining,
            compactBadge = formattedRemaining,
            detailSummary = "已用 ${formatCurrency(totalUsage, "USD")} / 总额度 ${formatCurrency(totalCredits, "USD")}",
            usedFraction = fraction,
            items = items,
            supportsLiveQuery = true,
            billingUrl = billingUrl(ProviderBalanceKind.OpenRouter, baseUrl),
            billingButtonTitle = billingActionTitle(ProviderBalanceKind.OpenRouter),
        )
    }

    fun parseMoonshot(bytes: ByteArray, baseUrl: String = "https://api.moonshot.cn/v1"): ProviderBalanceSnapshot {
        val root = parseObj(bytes)
        val payload = root["data"] as? JsonValue.Obj
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val available = doubleValue(payload["available_balance"])
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val voucher = doubleValue(payload["voucher_balance"]) ?: 0.0
        val cash = doubleValue(payload["cash_balance"]) ?: 0.0
        val currency = if (normalizedHost(baseUrl).contains("moonshot.ai")) "USD" else "CNY"
        val formattedAvailable = formatCurrency(available, currency)
        val items = listOf(
            ProviderBalanceItem(id = "ms-cash", label = "现金余额", value = formatCurrency(cash, currency)),
            ProviderBalanceItem(id = "ms-voucher", label = "代金券余额", value = formatCurrency(voucher, currency)),
        )
        return ProviderBalanceSnapshot(
            kind = ProviderBalanceKind.Moonshot,
            headlineLabel = "可用余额",
            headlineValue = formattedAvailable,
            compactBadge = formattedAvailable,
            detailSummary = "现金 ${formatCurrency(cash, currency)} · 代金券 ${formatCurrency(voucher, currency)}",
            items = items,
            supportsLiveQuery = true,
            billingUrl = billingUrl(ProviderBalanceKind.Moonshot, baseUrl),
            billingButtonTitle = billingActionTitle(ProviderBalanceKind.Moonshot),
        )
    }

    fun parseSiliconFlow(bytes: ByteArray, baseUrl: String = "https://api.siliconflow.cn/v1"): ProviderBalanceSnapshot {
        val root = parseObj(bytes)
        val payload = root["data"] as? JsonValue.Obj
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val gift = doubleValue(payload["balance"]) ?: 0.0
        val charge = doubleValue(payload["chargeBalance"]) ?: 0.0
        val total = doubleValue(payload["totalBalance"])
            ?: if (payload["balance"] != null || payload["chargeBalance"] != null) gift + charge else null
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val currency = if (normalizedHost(baseUrl).contains("siliconflow.com")) "USD" else "CNY"
        val formattedTotal = formatCurrency(total, currency)
        val items = listOf(
            ProviderBalanceItem(id = "sf-charge", label = "充值余额", value = formatCurrency(charge, currency)),
            ProviderBalanceItem(id = "sf-gift", label = "赠送余额", value = formatCurrency(gift, currency)),
        )
        return ProviderBalanceSnapshot(
            kind = ProviderBalanceKind.SiliconFlow,
            headlineLabel = "总可用余额",
            headlineValue = formattedTotal,
            compactBadge = formattedTotal,
            detailSummary = "充值 ${formatCurrency(charge, currency)} · 赠送 ${formatCurrency(gift, currency)}",
            items = items,
            supportsLiveQuery = true,
            billingUrl = billingUrl(ProviderBalanceKind.SiliconFlow, baseUrl),
            billingButtonTitle = billingActionTitle(ProviderBalanceKind.SiliconFlow),
        )
    }

    fun parseGitHubCopilot(bytes: ByteArray, baseUrl: String = "https://api.githubcopilot.com"): ProviderBalanceSnapshot {
        val root = parseObj(bytes)
        val plan = nonBlankString(root["copilot_plan"])
            ?: nonBlankString(root["access_type_sku"])
            ?: "Copilot"
        val resetDate = nonBlankString(root["quota_reset_date"])
            ?: nonBlankString(root["limited_user_reset_date"])

        val snapshots = root["quota_snapshots"] as? JsonValue.Obj
        val premium = snapshots?.get("premium_interactions") as? JsonValue.Obj
        if (premium != null) {
            val unlimited = premium["unlimited"]?.bool ?: false
            val entitlement = intValue(premium["entitlement"]) ?: 0
            val remaining = intValue(premium["remaining"]) ?: 0
            val percentRemaining = doubleValue(premium["percent_remaining"])
            val usedFraction: Float? = when {
                unlimited -> 0f
                percentRemaining != null -> (1.0 - percentRemaining / 100.0).toFloat().coerceIn(0f, 1f)
                entitlement > 0 -> ((entitlement - remaining).toDouble() / entitlement.toDouble()).toFloat().coerceIn(0f, 1f)
                else -> null
            }
            val headline = when {
                unlimited -> "无限额度"
                entitlement > 0 -> "$remaining / $entitlement"
                else -> "$remaining"
            }
            val compact = when {
                unlimited -> "无限"
                entitlement > 0 -> "$remaining/$entitlement"
                else -> "${remaining}次"
            }
            val items = mutableListOf(
                ProviderBalanceItem(id = "gh-plan", label = "订阅计划", value = plan),
            )
            if (percentRemaining != null && !unlimited) {
                items.add(
                    ProviderBalanceItem(
                        id = "gh-pct",
                        label = "高级请求剩余比例",
                        value = String.format(Locale.US, "%.1f%%", maxOf(0.0, percentRemaining)),
                        progress = usedFraction,
                    ),
                )
            }
            if (!resetDate.isNullOrEmpty()) {
                items.add(ProviderBalanceItem(id = "gh-reset", label = "配额重置日期", value = resetDate))
            }
            val summary = listOfNotNull("计划 $plan", resetDate?.let { "重置 $it" }).joinToString(" · ")
            return ProviderBalanceSnapshot(
                kind = ProviderBalanceKind.GithubCopilotOAuth,
                headlineLabel = "高级请求剩余",
                headlineValue = headline,
                compactBadge = compact,
                detailSummary = summary,
                usedFraction = usedFraction,
                items = items,
                supportsLiveQuery = true,
                billingUrl = billingUrl(ProviderBalanceKind.GithubCopilotOAuth, baseUrl),
                billingButtonTitle = billingActionTitle(ProviderBalanceKind.GithubCopilotOAuth),
            )
        }

        val limited = root["limited_user_quotas"] as? JsonValue.Obj
        val chatLeft = limited?.let { intValue(it["chat"]) }
        if (chatLeft != null) {
            val monthly = root["monthly_quotas"] as? JsonValue.Obj
            val chatTotal = monthly?.let { intValue(it["chat"]) }
            val headline = if (chatTotal != null) "$chatLeft / $chatTotal" else "$chatLeft"
            val usedFraction = chatTotal?.takeIf { it > 0 }?.let { total ->
                ((total - chatLeft).toDouble() / total.toDouble()).toFloat().coerceIn(0f, 1f)
            }
            val items = mutableListOf(ProviderBalanceItem(id = "gh-plan", label = "订阅计划", value = plan))
            if (!resetDate.isNullOrEmpty()) {
                items.add(ProviderBalanceItem(id = "gh-reset", label = "配额重置日期", value = resetDate))
            }
            return ProviderBalanceSnapshot(
                kind = ProviderBalanceKind.GithubCopilotOAuth,
                headlineLabel = "对话配额剩余",
                headlineValue = headline,
                compactBadge = if (chatTotal != null) "$chatLeft/$chatTotal" else "${chatLeft}次",
                detailSummary = if (resetDate != null) "计划 $plan · 重置 $resetDate" else "计划 $plan",
                usedFraction = usedFraction,
                items = items,
                supportsLiveQuery = true,
                billingUrl = billingUrl(ProviderBalanceKind.GithubCopilotOAuth, baseUrl),
                billingButtonTitle = billingActionTitle(ProviderBalanceKind.GithubCopilotOAuth),
            )
        }

        throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
    }

    fun parseOpenAIChatGPTUsage(bytes: ByteArray, baseUrl: String = "https://chatgpt.com/backend-api/codex"): ProviderBalanceSnapshot {
        val root = parseObj(bytes)
        val planType = nonBlankString(root["plan_type"]) ?: "ChatGPT"
        val rateLimit = root["rate_limit"] as? JsonValue.Obj
        val limitReached = rateLimit?.get("limit_reached")?.bool ?: false
        val primaryWindow = rateLimit?.get("primary_window") as? JsonValue.Obj
        val secondaryWindow = rateLimit?.get("secondary_window") as? JsonValue.Obj

        val items = mutableListOf(
            ProviderBalanceItem(id = "oai-plan", label = "订阅类型", value = planType.uppercase(Locale.US)),
        )

        var primaryUsedPct: Double? = null
        val primaryUsed = primaryWindow?.let { doubleValue(it["used_percent"]) }
        if (primaryUsed != null) {
            val clamped = primaryUsed.coerceIn(0.0, 100.0)
            primaryUsedPct = clamped
            val windowLabel = formatWindowDuration(intValue(primaryWindow["limit_window_seconds"]))
            val resetNote = formatResetCountdown(intValue(primaryWindow["reset_after_seconds"]))
            items.add(
                ProviderBalanceItem(
                    id = "oai-primary",
                    label = "${windowLabel}窗口",
                    value = "已用 ${clamped.roundToInt()}%",
                    progress = (clamped / 100.0).toFloat(),
                    note = resetNote,
                ),
            )
        }

        val secondaryUsed = secondaryWindow?.let { doubleValue(it["used_percent"]) }
        if (secondaryUsed != null) {
            val clamped = secondaryUsed.coerceIn(0.0, 100.0)
            val windowLabel = formatWindowDuration(intValue(secondaryWindow["limit_window_seconds"]))
            val resetNote = formatResetCountdown(intValue(secondaryWindow["reset_after_seconds"]))
            items.add(
                ProviderBalanceItem(
                    id = "oai-secondary",
                    label = "${windowLabel}窗口",
                    value = "已用 ${clamped.roundToInt()}%",
                    progress = (clamped / 100.0).toFloat(),
                    note = resetNote,
                ),
            )
        }

        val credits = root["credits"] as? JsonValue.Obj
        if (credits != null) {
            val unlimited = credits["unlimited"]?.bool ?: false
            val hasCredits = credits["has_credits"]?.bool ?: false
            val bal = doubleValue(credits["balance"])
            when {
                unlimited -> items.add(ProviderBalanceItem(id = "oai-credits", label = "额外 Credits", value = "无限"))
                hasCredits && bal != null ->
                    items.add(ProviderBalanceItem(id = "oai-credits", label = "额外 Credits", value = formatCurrency(bal, "USD")))
            }
        }

        val usedPct = primaryUsedPct ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)
        val remainingPct = maxOf(0, (100.0 - usedPct).roundToInt())
        val headlineValue = if (limitReached) "已达上限" else "剩余 ${remainingPct}%"
        val compact = if (limitReached) "限额" else "余${remainingPct}%"
        val resetSummary = formatResetCountdown(primaryWindow?.let { intValue(it["reset_after_seconds"]) })
        val detail = listOfNotNull(
            "订阅 ${planType.uppercase(Locale.US)}",
            "当前窗口已用 ${usedPct.roundToInt()}%",
            resetSummary,
        ).joinToString(" · ")

        return ProviderBalanceSnapshot(
            kind = ProviderBalanceKind.OpenaiOAuth,
            headlineLabel = "当前窗口剩余额度",
            headlineValue = headlineValue,
            compactBadge = compact,
            detailSummary = detail,
            usedFraction = (usedPct / 100.0).toFloat(),
            items = items,
            supportsLiveQuery = true,
            billingUrl = billingUrl(ProviderBalanceKind.OpenaiOAuth, baseUrl),
            billingButtonTitle = billingActionTitle(ProviderBalanceKind.OpenaiOAuth),
        )
    }

    // -------------------------------------------------------------------------
    // Helpers
    // -------------------------------------------------------------------------

    private fun parseObj(bytes: ByteArray): JsonValue.Obj =
        runCatching { CanonicalJson.parse(bytes) as? JsonValue.Obj }.getOrNull()
            ?: throw ProviderBalanceException(ProviderBalanceException.Kind.MALFORMED)

    private fun normalizedHost(raw: String): String {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return ""
        val parsed = runCatching { URI(trimmed) }.getOrNull()?.host
            ?: runCatching { URI("https://$trimmed") }.getOrNull()?.host
        return parsed?.lowercase(Locale.US).orEmpty()
    }

    private fun originUrl(raw: String): String? {
        val trimmed = raw.trim()
        if (trimmed.isEmpty()) return null
        val uri = runCatching { URI(trimmed) }.getOrNull() ?: return null
        val scheme = uri.scheme?.lowercase(Locale.US) ?: return null
        if (scheme != "https" && scheme != "http") return null
        val host = uri.host?.takeIf(String::isNotEmpty) ?: return null
        return if (uri.port > 0) "$scheme://$host:${uri.port}" else "$scheme://$host"
    }

    private fun formatCurrency(value: Double, code: String): String {
        val safe = if (value.isFinite()) value else 0.0
        val symbol = when (code.trim().uppercase(Locale.US)) {
            "CNY", "RMB", "" -> "¥"
            "USD" -> "$"
            "EUR" -> "€"
            else -> "${code.trim().uppercase(Locale.US)} "
        }
        val absVal = abs(safe)
        val prefix = if (safe < 0) "-" else ""
        return if (absVal > 0.0 && absVal < 0.01) {
            String.format(Locale.US, "%s%s%.4f", prefix, symbol, absVal)
        } else {
            String.format(Locale.US, "%s%s%.2f", prefix, symbol, absVal)
        }
    }

    private fun nonBlankString(value: JsonValue?): String? =
        value?.string?.trim()?.takeIf(String::isNotEmpty)

    private fun doubleValue(value: JsonValue?): Double? {
        val num = value?.number
        if (num != null && num.isFinite()) return num
        val str = value?.string?.trim()
        if (!str.isNullOrEmpty()) {
            val parsed = str.toDoubleOrNull()
            if (parsed != null && parsed.isFinite()) return parsed
        }
        return null
    }

    private fun intValue(value: JsonValue?): Int? = doubleValue(value)?.roundToInt()

    private fun formatWindowDuration(seconds: Int?): String {
        if (seconds == null || seconds <= 0) return "限额"
        if (seconds >= 86400) return "${(seconds.toDouble() / 86400.0).roundToInt()} 天"
        if (seconds >= 3600) return "${(seconds.toDouble() / 3600.0).roundToInt()} 小时"
        return "${maxOf(1, seconds / 60)} 分钟"
    }

    private fun formatResetCountdown(seconds: Int?): String? {
        if (seconds == null || seconds <= 0) return null
        val days = seconds / 86400
        val hours = (seconds % 86400) / 3600
        val mins = (seconds % 3600) / 60
        if (days > 0) return if (hours > 0) "约 $days 天 $hours 小时后重置" else "约 $days 天后重置"
        if (hours > 0) return if (mins > 0) "约 $hours 小时 $mins 分后重置" else "约 $hours 小时后重置"
        return "约 ${maxOf(1, mins)} 分钟后重置"
    }
}
