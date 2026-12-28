package dev.miao.core

import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFalse
import kotlin.test.assertTrue

class ProviderBalanceTest {
    @Test
    fun detectsKindsAndBillingUrls() {
        assertEquals(
            ProviderBalanceKind.MiaoWallet,
            ProviderBalance.detectKind("apiKey", "https://miao.biz/v1", isManagedMiaoWallet = true),
        )
        assertEquals(
            ProviderBalanceKind.GithubCopilotOAuth,
            ProviderBalance.detectKind("githubCopilotOAuth", "https://api.githubcopilot.com"),
        )
        assertEquals(
            ProviderBalanceKind.OpenaiOAuth,
            ProviderBalance.detectKind("openaiOAuth", "https://chatgpt.com/backend-api/codex"),
        )
        assertEquals(
            ProviderBalanceKind.DeepSeek,
            ProviderBalance.detectKind("apiKey", "https://api.deepseek.com/v1"),
        )
        assertEquals(
            ProviderBalanceKind.OpenRouter,
            ProviderBalance.detectKind("apiKey", "https://openrouter.ai/api/v1"),
        )
        assertEquals(
            ProviderBalanceKind.OpenaiApi,
            ProviderBalance.detectKind("apiKey", "https://api.openai.com/v1"),
        )
        assertEquals(
            ProviderBalanceKind.Custom,
            ProviderBalance.detectKind("apiKey", "https://custom.example.com/v1"),
        )

        assertEquals(
            "https://custom.example.com",
            ProviderBalance.billingUrl(ProviderBalanceKind.Custom, "https://custom.example.com/v1/chat"),
        )
        assertTrue(ProviderBalance.supportsLiveQuery(ProviderBalanceKind.DeepSeek))
        assertTrue(ProviderBalance.supportsLiveQuery(ProviderBalanceKind.GithubCopilotOAuth))
        assertTrue(ProviderBalance.supportsLiveQuery(ProviderBalanceKind.OpenaiOAuth))
        assertFalse(ProviderBalance.supportsLiveQuery(ProviderBalanceKind.OpenaiApi))
        assertFalse(ProviderBalance.supportsLiveQuery(ProviderBalanceKind.Volcengine))
    }

    @Test
    fun parsesDeepSeekBalance() {
        val json = """
        {
          "is_available": true,
          "balance_infos": [
            {
              "currency": "CNY",
              "total_balance": "12.50",
              "granted_balance": "2.50",
              "topped_up_balance": "10.00"
            }
          ]
        }
        """.trimIndent()
        val snap = ProviderBalance.parseDeepSeek(json.toByteArray())
        assertEquals("¥12.50", snap.headlineValue)
        assertEquals("¥12.50", snap.compactBadge)
        assertTrue(snap.detailSummary.contains("¥10.00"))
        assertEquals(1, snap.items.size)
    }

    @Test
    fun parsesOpenRouterCredits() {
        val json = """{"data":{"total_credits":25.0,"total_usage":3.45}}"""
        val snap = ProviderBalance.parseOpenRouter(json.toByteArray())
        assertEquals("$21.55", snap.headlineValue)
        assertEquals("$21.55", snap.compactBadge)
        assertTrue(kotlin.math.abs((snap.usedFraction ?: -1f) - (3.45f / 25.0f)) < 0.001f)
    }

    @Test
    fun parsesMoonshotAndSiliconFlow() {
        val ms = """{"code":0,"data":{"available_balance":15.23,"voucher_balance":10.0,"cash_balance":5.23},"status":true}"""
        val msSnap = ProviderBalance.parseMoonshot(ms.toByteArray())
        assertEquals("¥15.23", msSnap.headlineValue)
        assertEquals("¥15.23", msSnap.compactBadge)

        val sf = """{"code":20000,"status":true,"data":{"balance":"0.88","chargeBalance":"10.00","totalBalance":"10.88"}}"""
        val sfSnap = ProviderBalance.parseSiliconFlow(sf.toByteArray())
        assertEquals("¥10.88", sfSnap.headlineValue)
        assertEquals("¥10.88", sfSnap.compactBadge)
    }

    @Test
    fun parsesGitHubCopilotQuota() {
        val json = """
        {
          "copilot_plan": "individual_pro",
          "quota_reset_date": "2027-01-01",
          "quota_snapshots": {
            "premium_interactions": {
              "entitlement": 300,
              "remaining": 240,
              "percent_remaining": 80.0,
              "unlimited": false
            }
          }
        }
        """.trimIndent()
        val snap = ProviderBalance.parseGitHubCopilot(json.toByteArray())
        assertEquals("240 / 300", snap.headlineValue)
        assertEquals("240/300", snap.compactBadge)
        assertTrue(kotlin.math.abs((snap.usedFraction ?: -1f) - 0.2f) < 0.001f)
        assertTrue(snap.detailSummary.contains("2027-01-01"))
    }

    @Test
    fun parsesOpenAIChatGPTUsage() {
        val json = """
        {
          "plan_type": "plus",
          "rate_limit": {
            "allowed": true,
            "limit_reached": false,
            "primary_window": {
              "used_percent": 18,
              "limit_window_seconds": 18000,
              "reset_after_seconds": 9420
            },
            "secondary_window": {
              "used_percent": 42,
              "limit_window_seconds": 604800,
              "reset_after_seconds": 320000
            }
          }
        }
        """.trimIndent()
        val snap = ProviderBalance.parseOpenAIChatGPTUsage(json.toByteArray())
        assertEquals("剩余 82%", snap.headlineValue)
        assertEquals("余82%", snap.compactBadge)
        assertTrue(kotlin.math.abs((snap.usedFraction ?: -1f) - 0.18f) < 0.001f)
        assertEquals(3, snap.items.size)
    }
}
