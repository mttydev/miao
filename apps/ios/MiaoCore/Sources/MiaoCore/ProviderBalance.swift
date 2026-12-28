import Foundation

public enum ProviderBalanceKind: String, Sendable, Equatable, CaseIterable {
    case miaoWallet
    case deepseek
    case openrouter
    case moonshot
    case siliconflow
    case githubCopilotOAuth
    case openaiOAuth
    case commandCodeOAuth
    case openaiAPI
    case volcengine
    case zhipu
    case dashscope
    case custom
}

public enum ProviderBalanceError: Error, Sendable, Equatable {
    case missingCredentials
    case unauthorized
    case httpStatus(Int)
    case malformed
    case unsupported

    public var userMessage: String {
        switch self {
        case .missingCredentials:
            return "尚未配置有效的 API Key 或 OAuth 登录凭证"
        case .unauthorized:
            return "登录凭证已过期或无余额查询权限，请重新登录后重试"
        case .httpStatus(let code):
            return "服务商返回错误状态（HTTP \(code)），请稍后重试或前往官网查看"
        case .malformed:
            return "服务商返回的余额数据格式无法解析，请前往官方控制台查看"
        case .unsupported:
            return "该服务商暂不支持通过 API 直查余额，请点击下方入口前往官方控制台查看"
        }
    }
}

public struct ProviderBalanceItem: Sendable, Equatable, Identifiable {
    public let id: String
    public let label: String
    public let value: String
    public let progress: Double?
    public let note: String?

    public init(
        id: String,
        label: String,
        value: String,
        progress: Double? = nil,
        note: String? = nil
    ) {
        self.id = id
        self.label = label
        self.value = value
        self.progress = progress
        self.note = note
    }
}

public struct ProviderBalanceSnapshot: Sendable, Equatable {
    public let kind: ProviderBalanceKind
    public let headlineLabel: String
    public let headlineValue: String
    public let compactBadge: String?
    public let detailSummary: String
    public let usedFraction: Double?
    public let items: [ProviderBalanceItem]
    public let supportsLiveQuery: Bool
    public let billingURL: URL?
    public let billingButtonTitle: String
    public let fetchedAt: Date

    public init(
        kind: ProviderBalanceKind,
        headlineLabel: String,
        headlineValue: String,
        compactBadge: String?,
        detailSummary: String,
        usedFraction: Double? = nil,
        items: [ProviderBalanceItem] = [],
        supportsLiveQuery: Bool,
        billingURL: URL?,
        billingButtonTitle: String,
        fetchedAt: Date = Date()
    ) {
        self.kind = kind
        self.headlineLabel = headlineLabel
        self.headlineValue = headlineValue
        self.compactBadge = compactBadge
        self.detailSummary = detailSummary
        self.usedFraction = usedFraction
        self.items = items
        self.supportsLiveQuery = supportsLiveQuery
        self.billingURL = billingURL
        self.billingButtonTitle = billingButtonTitle
        self.fetchedAt = fetchedAt
    }
}

public enum ProviderBalance {
    public static func detectKind(
        authKindWire: String,
        baseURL: String,
        isManagedMiaoWallet: Bool = false
    ) -> ProviderBalanceKind {
        if isManagedMiaoWallet { return .miaoWallet }
        switch authKindWire.trimmingCharacters(in: .whitespacesAndNewlines) {
        case "githubCopilotOAuth":
            return .githubCopilotOAuth
        case "openaiOAuth":
            return .openaiOAuth
        case "commandCodeOAuth":
            return .commandCodeOAuth
        default:
            break
        }
        let host = normalizedHost(from: baseURL)
        if host == "miao.biz" || host.hasSuffix(".miao.biz") { return .miaoWallet }
        if host.contains("deepseek.com") { return .deepseek }
        if host.contains("openrouter.ai") { return .openrouter }
        if host.contains("moonshot.cn") || host.contains("moonshot.ai") { return .moonshot }
        if host.contains("siliconflow.cn") || host.contains("siliconflow.com") { return .siliconflow }
        if host.contains("openai.com") { return .openaiAPI }
        if host.contains("volces.com") || host.contains("volcengine.com") { return .volcengine }
        if host.contains("bigmodel.cn") { return .zhipu }
        if host.contains("aliyuncs.com") || host.contains("dashscope") { return .dashscope }
        if host.contains("githubcopilot.com") { return .githubCopilotOAuth }
        if host.contains("commandcode.ai") { return .commandCodeOAuth }
        return .custom
    }

    public static func supportsLiveQuery(for kind: ProviderBalanceKind) -> Bool {
        switch kind {
        case .miaoWallet, .deepseek, .openrouter, .moonshot, .siliconflow, .githubCopilotOAuth, .openaiOAuth:
            return true
        case .commandCodeOAuth, .openaiAPI, .volcengine, .zhipu, .dashscope, .custom:
            return false
        }
    }

    public static func billingURL(
        for kind: ProviderBalanceKind,
        baseURL: String,
        walletTopupURL: String? = nil
    ) -> URL? {
        switch kind {
        case .miaoWallet:
            if let walletTopupURL, !walletTopupURL.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
               let parsed = URL(string: walletTopupURL) {
                return parsed
            }
            return URL(string: "https://miao.biz/zh/account/topup/")
        case .deepseek:
            return URL(string: "https://platform.deepseek.com/top_up")
        case .openrouter:
            return URL(string: "https://openrouter.ai/credits")
        case .moonshot:
            return URL(string: "https://platform.moonshot.cn/console/pay")
        case .siliconflow:
            return URL(string: "https://cloud.siliconflow.cn/account/ak")
        case .githubCopilotOAuth:
            return URL(string: "https://github.com/settings/copilot/features")
        case .openaiOAuth:
            return URL(string: "https://chatgpt.com/#settings/Subscription")
        case .commandCodeOAuth:
            return URL(string: "https://commandcode.ai")
        case .openaiAPI:
            return URL(string: "https://platform.openai.com/settings/organization/billing/overview")
        case .volcengine:
            return URL(string: "https://console.volcengine.com/ark/region:ark+cn-beijing/openManagement")
        case .zhipu:
            return URL(string: "https://open.bigmodel.cn/finance-center/finance/overview")
        case .dashscope:
            return URL(string: "https://bailian.console.aliyun.com/")
        case .custom:
            return originURL(from: baseURL)
        }
    }

    public static func billingActionTitle(for kind: ProviderBalanceKind) -> String {
        switch kind {
        case .miaoWallet:
            return "前往 miao.biz 充值 / 账单"
        case .githubCopilotOAuth:
            return "打开 GitHub Copilot 配额页"
        case .openaiOAuth:
            return "打开 ChatGPT 订阅与用量页"
        case .commandCodeOAuth:
            return "打开 Command Code 控制台"
        case .custom:
            return "打开服务商官网"
        default:
            return "打开官方余额 / 账单控制台"
        }
    }

    public static func fromMiaoWallet(_ wallet: MiaoWalletSnapshot) -> ProviderBalanceSnapshot {
        var items: [ProviderBalanceItem] = [
            ProviderBalanceItem(
                id: "used",
                label: "累计已用",
                value: formatCurrency(wallet.used, code: wallet.currency)
            )
        ]
        if let limit = wallet.limit, limit.isFinite, limit >= 0 {
            items.append(
                ProviderBalanceItem(
                    id: "limit",
                    label: "账户总额度",
                    value: formatCurrency(limit, code: wallet.currency)
                )
            )
        }
        items.append(
            ProviderBalanceItem(
                id: "models",
                label: "可用内置模型",
                value: "\(wallet.models.count) 个"
            )
        )
        return ProviderBalanceSnapshot(
            kind: .miaoWallet,
            headlineLabel: wallet.headlineLabel,
            headlineValue: wallet.formattedHeadlineAmount,
            compactBadge: wallet.formattedHeadlineAmount,
            detailSummary: wallet.detailSummary,
            usedFraction: wallet.usedFraction,
            items: items,
            supportsLiveQuery: true,
            billingURL: billingURL(for: .miaoWallet, baseURL: wallet.baseURL, walletTopupURL: wallet.topupURL),
            billingButtonTitle: billingActionTitle(for: .miaoWallet)
        )
    }

    public static func consoleOnlySnapshot(kind: ProviderBalanceKind, baseURL: String) -> ProviderBalanceSnapshot {
        ProviderBalanceSnapshot(
            kind: kind,
            headlineLabel: "官方控制台查看",
            headlineValue: "暂不支持直查",
            compactBadge: nil,
            detailSummary: "该服务商未开放第三方客户端余额直查接口，可点击下方按钮直达官方余额与账单页面。",
            usedFraction: nil,
            items: [],
            supportsLiveQuery: false,
            billingURL: billingURL(for: kind, baseURL: baseURL),
            billingButtonTitle: billingActionTitle(for: kind)
        )
    }

    public static func fetch(
        kind: ProviderBalanceKind,
        baseURL: String,
        apiKey: String,
        oauthAccountID: String = "",
        session: URLSession = .shared
    ) async throws -> ProviderBalanceSnapshot {
        guard supportsLiveQuery(for: kind), kind != .miaoWallet else {
            return consoleOnlySnapshot(kind: kind, baseURL: baseURL)
        }
        let token = apiKey.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !token.isEmpty else { throw ProviderBalanceError.missingCredentials }

        let request: URLRequest
        switch kind {
        case .deepseek:
            guard let url = URL(string: "https://api.deepseek.com/user/balance") else { throw ProviderBalanceError.malformed }
            var req = URLRequest(url: url)
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            request = req
        case .openrouter:
            guard let url = URL(string: "https://openrouter.ai/api/v1/credits") else { throw ProviderBalanceError.malformed }
            var req = URLRequest(url: url)
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            request = req
        case .moonshot:
            let host = normalizedHost(from: baseURL)
            let endpoint = host.contains("moonshot.ai")
                ? "https://api.moonshot.ai/v1/users/me/balance"
                : "https://api.moonshot.cn/v1/users/me/balance"
            guard let url = URL(string: endpoint) else { throw ProviderBalanceError.malformed }
            var req = URLRequest(url: url)
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            request = req
        case .siliconflow:
            let host = normalizedHost(from: baseURL)
            let endpoint = host.contains("siliconflow.com")
                ? "https://api.siliconflow.com/v1/user/info"
                : "https://api.siliconflow.cn/v1/user/info"
            guard let url = URL(string: endpoint) else { throw ProviderBalanceError.malformed }
            var req = URLRequest(url: url)
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            request = req
        case .githubCopilotOAuth:
            guard let url = URL(string: "https://api.github.com/copilot_internal/user") else { throw ProviderBalanceError.malformed }
            var req = URLRequest(url: url)
            req.setValue("token \(token)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            req.setValue("miao-ios", forHTTPHeaderField: "User-Agent")
            request = req
        case .openaiOAuth:
            guard let url = URL(string: "https://chatgpt.com/backend-api/wham/usage") else { throw ProviderBalanceError.malformed }
            var req = URLRequest(url: url)
            req.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
            req.setValue("application/json", forHTTPHeaderField: "Accept")
            let account = oauthAccountID.trimmingCharacters(in: .whitespacesAndNewlines)
            if !account.isEmpty {
                req.setValue(account, forHTTPHeaderField: "ChatGPT-Account-Id")
            }
            request = req
        default:
            throw ProviderBalanceError.unsupported
        }

        var timedRequest = request
        timedRequest.timeoutInterval = 15

        let (data, response) = try await session.data(for: timedRequest)
        guard let http = response as? HTTPURLResponse else { throw ProviderBalanceError.malformed }
        if http.statusCode == 401 || http.statusCode == 403 {
            throw ProviderBalanceError.unauthorized
        }
        guard (200..<300).contains(http.statusCode) else {
            throw ProviderBalanceError.httpStatus(http.statusCode)
        }

        switch kind {
        case .deepseek:
            return try parseDeepSeek(data, baseURL: baseURL)
        case .openrouter:
            return try parseOpenRouter(data, baseURL: baseURL)
        case .moonshot:
            return try parseMoonshot(data, baseURL: baseURL)
        case .siliconflow:
            return try parseSiliconFlow(data, baseURL: baseURL)
        case .githubCopilotOAuth:
            return try parseGitHubCopilot(data, baseURL: baseURL)
        case .openaiOAuth:
            return try parseOpenAIChatGPTUsage(data, baseURL: baseURL)
        default:
            throw ProviderBalanceError.unsupported
        }
    }

    // MARK: - Parsers

    public static func parseDeepSeek(_ data: Data, baseURL: String = "https://api.deepseek.com/v1") throws -> ProviderBalanceSnapshot {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let infos = root["balance_infos"] as? [[String: Any]] else {
            throw ProviderBalanceError.malformed
        }
        let isAvailable = (root["is_available"] as? Bool) ?? true
        if infos.isEmpty {
            return ProviderBalanceSnapshot(
                kind: .deepseek,
                headlineLabel: "可用余额",
                headlineValue: isAvailable ? "¥0.00" : "余额不足",
                compactBadge: "¥0.00",
                detailSummary: isAvailable ? "当前账户无余额记录" : "当前账户余额不足，请充值后继续使用",
                supportsLiveQuery: true,
                billingURL: billingURL(for: .deepseek, baseURL: baseURL),
                billingButtonTitle: billingActionTitle(for: .deepseek)
            )
        }

        let primary = infos.first(where: { (stringValue($0["currency"])?.uppercased() == "CNY") && (doubleValue($0["total_balance"]) ?? 0) > 0 })
            ?? infos.first(where: { (doubleValue($0["total_balance"]) ?? 0) > 0 })
            ?? infos[0]

        let currency = stringValue(primary["currency"]) ?? "CNY"
        let total = doubleValue(primary["total_balance"]) ?? 0
        let granted = doubleValue(primary["granted_balance"]) ?? 0
        let toppedUp = doubleValue(primary["topped_up_balance"]) ?? 0
        let formattedTotal = formatCurrency(total, code: currency)

        var items: [ProviderBalanceItem] = []
        for (idx, info) in infos.enumerated() {
            let curr = stringValue(info["currency"]) ?? "CNY"
            let t = doubleValue(info["total_balance"]) ?? 0
            let g = doubleValue(info["granted_balance"]) ?? 0
            let top = doubleValue(info["topped_up_balance"]) ?? 0
            items.append(
                ProviderBalanceItem(
                    id: "ds-\(idx)-\(curr)",
                    label: "\(curr.uppercased()) 余额",
                    value: formatCurrency(t, code: curr),
                    note: "充值 \(formatCurrency(top, code: curr)) · 赠金 \(formatCurrency(g, code: curr))"
                )
            )
        }

        let detail = isAvailable
            ? "充值 \(formatCurrency(toppedUp, code: currency)) · 赠金 \(formatCurrency(granted, code: currency))"
            : "余额已耗尽 · 充值 \(formatCurrency(toppedUp, code: currency))"
        return ProviderBalanceSnapshot(
            kind: .deepseek,
            headlineLabel: isAvailable ? "可用余额" : "余额不足",
            headlineValue: formattedTotal,
            compactBadge: formattedTotal,
            detailSummary: detail,
            items: items,
            supportsLiveQuery: true,
            billingURL: billingURL(for: .deepseek, baseURL: baseURL),
            billingButtonTitle: billingActionTitle(for: .deepseek)
        )
    }

    public static func parseOpenRouter(_ data: Data, baseURL: String = "https://openrouter.ai/api/v1") throws -> ProviderBalanceSnapshot {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let payload = root["data"] as? [String: Any],
              let totalCredits = doubleValue(payload["total_credits"]),
              let totalUsage = doubleValue(payload["total_usage"]) else {
            throw ProviderBalanceError.malformed
        }
        let remaining = max(0, totalCredits - totalUsage)
        let fraction = totalCredits > 0 ? min(1, max(0, totalUsage / totalCredits)) : nil
        let formattedRemaining = formatCurrency(remaining, code: "USD")
        let items = [
            ProviderBalanceItem(id: "or-used", label: "累计已用", value: formatCurrency(totalUsage, code: "USD")),
            ProviderBalanceItem(id: "or-total", label: "累计充值额度", value: formatCurrency(totalCredits, code: "USD")),
        ]
        return ProviderBalanceSnapshot(
            kind: .openrouter,
            headlineLabel: "剩余额度",
            headlineValue: formattedRemaining,
            compactBadge: formattedRemaining,
            detailSummary: "已用 \(formatCurrency(totalUsage, code: "USD")) / 总额度 \(formatCurrency(totalCredits, code: "USD"))",
            usedFraction: fraction,
            items: items,
            supportsLiveQuery: true,
            billingURL: billingURL(for: .openrouter, baseURL: baseURL),
            billingButtonTitle: billingActionTitle(for: .openrouter)
        )
    }

    public static func parseMoonshot(_ data: Data, baseURL: String = "https://api.moonshot.cn/v1") throws -> ProviderBalanceSnapshot {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let payload = root["data"] as? [String: Any],
              let available = doubleValue(payload["available_balance"]) else {
            throw ProviderBalanceError.malformed
        }
        let voucher = doubleValue(payload["voucher_balance"]) ?? 0
        let cash = doubleValue(payload["cash_balance"]) ?? 0
        let currency = normalizedHost(from: baseURL).contains("moonshot.ai") ? "USD" : "CNY"
        let formattedAvailable = formatCurrency(available, code: currency)
        let items = [
            ProviderBalanceItem(id: "ms-cash", label: "现金余额", value: formatCurrency(cash, code: currency)),
            ProviderBalanceItem(id: "ms-voucher", label: "代金券余额", value: formatCurrency(voucher, code: currency)),
        ]
        return ProviderBalanceSnapshot(
            kind: .moonshot,
            headlineLabel: "可用余额",
            headlineValue: formattedAvailable,
            compactBadge: formattedAvailable,
            detailSummary: "现金 \(formatCurrency(cash, code: currency)) · 代金券 \(formatCurrency(voucher, code: currency))",
            items: items,
            supportsLiveQuery: true,
            billingURL: billingURL(for: .moonshot, baseURL: baseURL),
            billingButtonTitle: billingActionTitle(for: .moonshot)
        )
    }

    public static func parseSiliconFlow(_ data: Data, baseURL: String = "https://api.siliconflow.cn/v1") throws -> ProviderBalanceSnapshot {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any],
              let payload = root["data"] as? [String: Any] else {
            throw ProviderBalanceError.malformed
        }
        let gift = doubleValue(payload["balance"]) ?? 0
        let charge = doubleValue(payload["chargeBalance"]) ?? 0
        guard let total = doubleValue(payload["totalBalance"]) ?? (payload["balance"] != nil || payload["chargeBalance"] != nil ? (gift + charge) : nil) else {
            throw ProviderBalanceError.malformed
        }
        let currency = normalizedHost(from: baseURL).contains("siliconflow.com") ? "USD" : "CNY"
        let formattedTotal = formatCurrency(total, code: currency)
        let items = [
            ProviderBalanceItem(id: "sf-charge", label: "充值余额", value: formatCurrency(charge, code: currency)),
            ProviderBalanceItem(id: "sf-gift", label: "赠送余额", value: formatCurrency(gift, code: currency)),
        ]
        return ProviderBalanceSnapshot(
            kind: .siliconflow,
            headlineLabel: "总可用余额",
            headlineValue: formattedTotal,
            compactBadge: formattedTotal,
            detailSummary: "充值 \(formatCurrency(charge, code: currency)) · 赠送 \(formatCurrency(gift, code: currency))",
            items: items,
            supportsLiveQuery: true,
            billingURL: billingURL(for: .siliconflow, baseURL: baseURL),
            billingButtonTitle: billingActionTitle(for: .siliconflow)
        )
    }

    public static func parseGitHubCopilot(_ data: Data, baseURL: String = "https://api.githubcopilot.com") throws -> ProviderBalanceSnapshot {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw ProviderBalanceError.malformed
        }
        let plan = stringValue(root["copilot_plan"]) ?? stringValue(root["access_type_sku"]) ?? "Copilot"
        let resetDate = stringValue(root["quota_reset_date"]) ?? stringValue(root["limited_user_reset_date"])

        if let snapshots = root["quota_snapshots"] as? [String: Any],
           let premium = snapshots["premium_interactions"] as? [String: Any] {
            let unlimited = (premium["unlimited"] as? Bool) ?? false
            let entitlement = intValue(premium["entitlement"]) ?? 0
            let remaining = intValue(premium["remaining"]) ?? 0
            let percentRemaining = doubleValue(premium["percent_remaining"])
            let usedFraction: Double?
            if unlimited {
                usedFraction = 0
            } else if let pct = percentRemaining {
                usedFraction = min(1, max(0, 1.0 - pct / 100.0))
            } else if entitlement > 0 {
                usedFraction = min(1, max(0, Double(entitlement - remaining) / Double(entitlement)))
            } else {
                usedFraction = nil
            }

            let headline = unlimited ? "无限额度" : (entitlement > 0 ? "\(remaining) / \(entitlement)" : "\(remaining)")
            let compact = unlimited ? "无限" : (entitlement > 0 ? "\(remaining)/\(entitlement)" : "\(remaining)次")
            var items: [ProviderBalanceItem] = [
                ProviderBalanceItem(id: "gh-plan", label: "订阅计划", value: plan)
            ]
            if let pct = percentRemaining, !unlimited {
                items.append(
                    ProviderBalanceItem(
                        id: "gh-pct",
                        label: "高级请求剩余比例",
                        value: String(format: "%.1f%%", max(0, pct)),
                        progress: usedFraction
                    )
                )
            }
            if let resetDate, !resetDate.isEmpty {
                items.append(ProviderBalanceItem(id: "gh-reset", label: "配额重置日期", value: resetDate))
            }
            let summaryParts = [
                "计划 \(plan)",
                resetDate.map { "重置 \($0)" }
            ].compactMap { $0 }
            return ProviderBalanceSnapshot(
                kind: .githubCopilotOAuth,
                headlineLabel: "高级请求剩余",
                headlineValue: headline,
                compactBadge: compact,
                detailSummary: summaryParts.joined(separator: " · "),
                usedFraction: usedFraction,
                items: items,
                supportsLiveQuery: true,
                billingURL: billingURL(for: .githubCopilotOAuth, baseURL: baseURL),
                billingButtonTitle: billingActionTitle(for: .githubCopilotOAuth)
            )
        }

        if let limited = root["limited_user_quotas"] as? [String: Any],
           let chatLeft = intValue(limited["chat"]) {
            let monthly = root["monthly_quotas"] as? [String: Any]
            let chatTotal = intValue(monthly?["chat"])
            let headline = chatTotal.map { "\(chatLeft) / \($0)" } ?? "\(chatLeft)"
            let usedFraction = chatTotal.flatMap { total -> Double? in
                guard total > 0 else { return nil }
                return min(1, max(0, Double(total - chatLeft) / Double(total)))
            }
            var items = [ProviderBalanceItem(id: "gh-plan", label: "订阅计划", value: plan)]
            if let resetDate, !resetDate.isEmpty {
                items.append(ProviderBalanceItem(id: "gh-reset", label: "配额重置日期", value: resetDate))
            }
            return ProviderBalanceSnapshot(
                kind: .githubCopilotOAuth,
                headlineLabel: "对话配额剩余",
                headlineValue: headline,
                compactBadge: chatTotal.map { "\(chatLeft)/\($0)" } ?? "\(chatLeft)次",
                detailSummary: resetDate.map { "计划 \(plan) · 重置 \($0)" } ?? "计划 \(plan)",
                usedFraction: usedFraction,
                items: items,
                supportsLiveQuery: true,
                billingURL: billingURL(for: .githubCopilotOAuth, baseURL: baseURL),
                billingButtonTitle: billingActionTitle(for: .githubCopilotOAuth)
            )
        }

        throw ProviderBalanceError.malformed
    }

    public static func parseOpenAIChatGPTUsage(_ data: Data, baseURL: String = "https://chatgpt.com/backend-api/codex") throws -> ProviderBalanceSnapshot {
        guard let root = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw ProviderBalanceError.malformed
        }
        let planType = stringValue(root["plan_type"]) ?? "ChatGPT"
        let rateLimit = root["rate_limit"] as? [String: Any]
        let limitReached = (rateLimit?["limit_reached"] as? Bool) ?? false
        let primaryWindow = rateLimit?["primary_window"] as? [String: Any]
        let secondaryWindow = rateLimit?["secondary_window"] as? [String: Any]

        var items: [ProviderBalanceItem] = [
            ProviderBalanceItem(id: "oai-plan", label: "订阅类型", value: planType.uppercased())
        ]

        var primaryUsedPct: Double?
        if let primaryWindow, let used = doubleValue(primaryWindow["used_percent"]) {
            let clamped = min(100, max(0, used))
            primaryUsedPct = clamped
            let windowLabel = formatWindowDuration(intValue(primaryWindow["limit_window_seconds"]))
            let resetNote = formatResetCountdown(intValue(primaryWindow["reset_after_seconds"]))
            items.append(
                ProviderBalanceItem(
                    id: "oai-primary",
                    label: "\(windowLabel)窗口",
                    value: "已用 \(Int(clamped.rounded()))%",
                    progress: clamped / 100.0,
                    note: resetNote
                )
            )
        }

        if let secondaryWindow, let used = doubleValue(secondaryWindow["used_percent"]) {
            let clamped = min(100, max(0, used))
            let windowLabel = formatWindowDuration(intValue(secondaryWindow["limit_window_seconds"]))
            let resetNote = formatResetCountdown(intValue(secondaryWindow["reset_after_seconds"]))
            items.append(
                ProviderBalanceItem(
                    id: "oai-secondary",
                    label: "\(windowLabel)窗口",
                    value: "已用 \(Int(clamped.rounded()))%",
                    progress: clamped / 100.0,
                    note: resetNote
                )
            )
        }

        if let credits = root["credits"] as? [String: Any] {
            let unlimited = (credits["unlimited"] as? Bool) ?? false
            let hasCredits = (credits["has_credits"] as? Bool) ?? false
            if unlimited {
                items.append(ProviderBalanceItem(id: "oai-credits", label: "额外 Credits", value: "无限"))
            } else if hasCredits, let bal = doubleValue(credits["balance"]) {
                items.append(ProviderBalanceItem(id: "oai-credits", label: "额外 Credits", value: formatCurrency(bal, code: "USD")))
            }
        }

        guard let primaryUsedPct else {
            throw ProviderBalanceError.malformed
        }

        let remainingPct = max(0, Int((100.0 - primaryUsedPct).rounded()))
        let headlineValue = limitReached ? "已达上限" : "剩余 \(remainingPct)%"
        let compact = limitReached ? "限额" : "余\(remainingPct)%"
        let resetSummary = formatResetCountdown(intValue(primaryWindow?["reset_after_seconds"]))
        let detail = [
            "订阅 \(planType.uppercased())",
            "当前窗口已用 \(Int(primaryUsedPct.rounded()))%",
            resetSummary
        ].compactMap { $0 }.joined(separator: " · ")

        return ProviderBalanceSnapshot(
            kind: .openaiOAuth,
            headlineLabel: "当前窗口剩余额度",
            headlineValue: headlineValue,
            compactBadge: compact,
            detailSummary: detail,
            usedFraction: primaryUsedPct / 100.0,
            items: items,
            supportsLiveQuery: true,
            billingURL: billingURL(for: .openaiOAuth, baseURL: baseURL),
            billingButtonTitle: billingActionTitle(for: .openaiOAuth)
        )
    }

    // MARK: - Helpers

    private static func normalizedHost(from raw: String) -> String {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return "" }
        if let host = URL(string: trimmed)?.host {
            return host.lowercased()
        }
        if let host = URL(string: "https://\(trimmed)")?.host {
            return host.lowercased()
        }
        return ""
    }

    private static func originURL(from raw: String) -> URL? {
        let trimmed = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return nil }
        guard let url = URL(string: trimmed),
              let scheme = url.scheme?.lowercased(),
              (scheme == "https" || scheme == "http"),
              let host = url.host, !host.isEmpty else {
            return nil
        }
        var components = URLComponents()
        components.scheme = scheme
        components.host = host
        components.port = url.port
        return components.url
    }

    private static func formatCurrency(_ value: Double, code: String) -> String {
        let safe = value.isFinite ? value : 0
        let symbol: String
        switch code.trimmingCharacters(in: .whitespacesAndNewlines).uppercased() {
        case "CNY", "RMB", "":
            symbol = "¥"
        case "USD":
            symbol = "$"
        case "EUR":
            symbol = "€"
        default:
            symbol = "\(code.trimmingCharacters(in: .whitespacesAndNewlines).uppercased()) "
        }
        let absVal = abs(safe)
        let prefix = safe < 0 ? "-" : ""
        if absVal > 0 && absVal < 0.01 {
            return String(format: "%@%@%.4f", prefix, symbol, absVal)
        }
        return String(format: "%@%@%.2f", prefix, symbol, absVal)
    }

    private static func stringValue(_ raw: Any?) -> String? {
        if let str = raw as? String {
            let trimmed = str.trimmingCharacters(in: .whitespacesAndNewlines)
            return trimmed.isEmpty ? nil : trimmed
        }
        return nil
    }

    private static func doubleValue(_ raw: Any?) -> Double? {
        if let num = raw as? NSNumber {
            // Avoid treating JSON booleans as numeric 0/1.
            if CFGetTypeID(num) == CFBooleanGetTypeID() { return nil }
            let val = num.doubleValue
            return val.isFinite ? val : nil
        }
        if let str = raw as? String, let val = Double(str.trimmingCharacters(in: .whitespacesAndNewlines)), val.isFinite {
            return val
        }
        return nil
    }

    private static func intValue(_ raw: Any?) -> Int? {
        guard let d = doubleValue(raw) else { return nil }
        return Int(d.rounded())
    }

    private static func formatWindowDuration(_ seconds: Int?) -> String {
        guard let seconds, seconds > 0 else { return "限额" }
        if seconds >= 86400 {
            let days = Int((Double(seconds) / 86400.0).rounded())
            return "\(days) 天"
        }
        if seconds >= 3600 {
            let hours = Int((Double(seconds) / 3600.0).rounded())
            return "\(hours) 小时"
        }
        let mins = max(1, seconds / 60)
        return "\(mins) 分钟"
    }

    private static func formatResetCountdown(_ seconds: Int?) -> String? {
        guard let seconds, seconds > 0 else { return nil }
        let days = seconds / 86400
        let hours = (seconds % 86400) / 3600
        let mins = (seconds % 3600) / 60
        if days > 0 {
            return hours > 0 ? "约 \(days) 天 \(hours) 小时后重置" : "约 \(days) 天后重置"
        }
        if hours > 0 {
            return mins > 0 ? "约 \(hours) 小时 \(mins) 分后重置" : "约 \(hours) 小时后重置"
        }
        return "约 \(max(1, mins)) 分钟后重置"
    }
}
