import XCTest
@testable import MiaoCore

final class ProviderBalanceTests: XCTestCase {
    func testDetectsKindsAndBillingURLs() {
        XCTAssertEqual(
            ProviderBalance.detectKind(authKindWire: "apiKey", baseURL: "https://miao.biz/v1", isManagedMiaoWallet: true),
            .miaoWallet
        )
        XCTAssertEqual(
            ProviderBalance.detectKind(authKindWire: "githubCopilotOAuth", baseURL: "https://api.githubcopilot.com"),
            .githubCopilotOAuth
        )
        XCTAssertEqual(
            ProviderBalance.detectKind(authKindWire: "openaiOAuth", baseURL: "https://chatgpt.com/backend-api/codex"),
            .openaiOAuth
        )
        XCTAssertEqual(
            ProviderBalance.detectKind(authKindWire: "apiKey", baseURL: "https://api.deepseek.com/v1"),
            .deepseek
        )
        XCTAssertEqual(
            ProviderBalance.detectKind(authKindWire: "apiKey", baseURL: "https://openrouter.ai/api/v1"),
            .openrouter
        )
        XCTAssertEqual(
            ProviderBalance.detectKind(authKindWire: "apiKey", baseURL: "https://api.openai.com/v1"),
            .openaiAPI
        )
        XCTAssertEqual(
            ProviderBalance.detectKind(authKindWire: "apiKey", baseURL: "https://custom.example.com/v1"),
            .custom
        )

        XCTAssertEqual(
            ProviderBalance.billingURL(for: .custom, baseURL: "https://custom.example.com/v1/chat")?.absoluteString,
            "https://custom.example.com"
        )
        XCTAssertTrue(ProviderBalance.supportsLiveQuery(for: .deepseek))
        XCTAssertTrue(ProviderBalance.supportsLiveQuery(for: .githubCopilotOAuth))
        XCTAssertTrue(ProviderBalance.supportsLiveQuery(for: .openaiOAuth))
        XCTAssertFalse(ProviderBalance.supportsLiveQuery(for: .openaiAPI))
        XCTAssertFalse(ProviderBalance.supportsLiveQuery(for: .volcengine))
    }

    func testParsesDeepSeekBalance() throws {
        let json = """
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
        """
        let snap = try ProviderBalance.parseDeepSeek(Data(json.utf8))
        XCTAssertEqual(snap.headlineValue, "¥12.50")
        XCTAssertEqual(snap.compactBadge, "¥12.50")
        XCTAssertTrue(snap.detailSummary.contains("¥10.00"))
        XCTAssertEqual(snap.items.count, 1)
    }

    func testParsesOpenRouterCredits() throws {
        let json = """
        {
          "data": {
            "total_credits": 25.0,
            "total_usage": 3.45
          }
        }
        """
        let snap = try ProviderBalance.parseOpenRouter(Data(json.utf8))
        XCTAssertEqual(snap.headlineValue, "$21.55")
        XCTAssertEqual(snap.compactBadge, "$21.55")
        XCTAssertEqual(snap.usedFraction ?? -1, 3.45 / 25.0, accuracy: 0.001)
    }

    func testParsesMoonshotAndSiliconFlow() throws {
        let ms = """
        {"code":0,"data":{"available_balance":15.23,"voucher_balance":10.0,"cash_balance":5.23},"status":true}
        """
        let msSnap = try ProviderBalance.parseMoonshot(Data(ms.utf8))
        XCTAssertEqual(msSnap.headlineValue, "¥15.23")
        XCTAssertEqual(msSnap.compactBadge, "¥15.23")

        let sf = """
        {"code":20000,"status":true,"data":{"balance":"0.88","chargeBalance":"10.00","totalBalance":"10.88"}}
        """
        let sfSnap = try ProviderBalance.parseSiliconFlow(Data(sf.utf8))
        XCTAssertEqual(sfSnap.headlineValue, "¥10.88")
        XCTAssertEqual(sfSnap.compactBadge, "¥10.88")
    }

    func testParsesGitHubCopilotQuota() throws {
        let json = """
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
        """
        let snap = try ProviderBalance.parseGitHubCopilot(Data(json.utf8))
        XCTAssertEqual(snap.headlineValue, "240 / 300")
        XCTAssertEqual(snap.compactBadge, "240/300")
        XCTAssertEqual(snap.usedFraction ?? -1, 0.2, accuracy: 0.001)
        XCTAssertTrue(snap.detailSummary.contains("2027-01-01"))
    }

    func testParsesOpenAIChatGPTUsage() throws {
        let json = """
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
        """
        let snap = try ProviderBalance.parseOpenAIChatGPTUsage(Data(json.utf8))
        XCTAssertEqual(snap.headlineValue, "剩余 82%")
        XCTAssertEqual(snap.compactBadge, "余82%")
        XCTAssertEqual(snap.usedFraction ?? -1, 0.18, accuracy: 0.001)
        XCTAssertEqual(snap.items.count, 3)
    }
}
