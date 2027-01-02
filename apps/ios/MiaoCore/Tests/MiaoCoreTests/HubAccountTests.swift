import XCTest
import CryptoKit
@testable import MiaoCore

final class HubAccountTests: XCTestCase {
    func testAccountEndpointRejectsCredentialsPathsAndInsecureRemoteOrigins() throws {
        for raw in ["http://example.invalid", "https://owner:password@example.invalid",
                    "https://example.invalid/path", "https://example.invalid?token=secret",
                    "https://example.invalid#secret"] {
            XCTAssertThrowsError(try HubAccount(origin: URL(string: raw)!, allowLoopbackHTTP: true))
        }
        XCTAssertNoThrow(try HubAccount(origin: URL(string: "https://example.invalid/")!))
        XCTAssertThrowsError(try HubAccount(origin: URL(string: "http://127.0.0.1:4600")!))
        XCTAssertNoThrow(try HubAccount(origin: URL(string: "http://127.0.0.1:4600")!, allowLoopbackHTTP: true))
    }

    /// A session's kind is what the console files it under, and a client that
    /// does not declare itself falls back to its User-Agent. This asserts the
    /// declaration reaches the wire with the name the hub knows.
    func testExchangeDeclaresItselfAsThePhoneApp() throws {
        let encoded = try JSONEncoder().encode(HubAccount.Exchange(code: "one-time", client: "ios"))
        let body = try XCTUnwrap(JSONSerialization.jsonObject(with: encoded) as? [String: String])
        XCTAssertEqual(Set(body.keys), Set(["client", "code"]))
        XCTAssertEqual(body["client"], "ios")
        XCTAssertEqual(body["code"], "one-time")
    }

    func testRelayRequestKeepsBearerOutOfURLsAndRejectsDifferentOrigins() async throws {
        let account = try HubAccount(origin: URL(string: "https://relay.invalid")!)
        let hostID = "host_abcdefghijklmnop"
        let request = try await account.relayRequest(hubURL: URL(string: "HTTPS://RELAY.invalid:443/")!,
                                                    hostID: hostID, token: "short.jwt.token")
        let runtimeID = UUID().uuidString
        let selected = try await account.relayRequest(hubURL: URL(string: "https://relay.invalid")!,
                                                     hostID: hostID, runtimeID: runtimeID, token: "short.jwt.token")
        XCTAssertTrue(selected.url!.absoluteString.contains("runtimeID=" + runtimeID))
        XCTAssertEqual(request.url?.scheme, "wss")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer short.jwt.token")
        XCTAssertFalse(request.url!.absoluteString.contains("short.jwt.token"))
        for raw in ["https://other.invalid", "https://relay.invalid:8443", "http://relay.invalid",
                    "https://relay.invalid/path", "https://user@relay.invalid", "https://relay.invalid?token=secret"] {
            do {
                _ = try await account.relayRequest(hubURL: URL(string: raw)!, hostID: hostID, token: "short.jwt.token")
                XCTFail("Accepted a different relay origin")
            } catch { XCTAssertEqual(error as? HubAccountError, .invalidEndpoint) }
        }
        do {
            _ = try await account.relayRequest(hubURL: URL(string: "https://relay.invalid")!, hostID: hostID, token: "bad\r\nheader")
            XCTFail("Accepted a header injection")
        } catch { XCTAssertEqual(error as? HubAccountError, .invalidEndpoint) }
        await account.close()
    }

    func testEmptyAccountRequiresAuthenticationAndCanSignOutWithoutNetwork() async throws {
        let account = try HubAccount(origin: URL(string: "https://example.invalid")!,
                                     keychainService: "miao.hub.test." + UUID().uuidString)
        let restored = try await account.restore()
        XCTAssertFalse(restored)
        do {
            _ = try await account.bearer()
            XCTFail("Unsigned account supplied a bearer")
        } catch { XCTAssertEqual(error as? HubAccountError, .authenticationRequired) }
        try await account.signOut()
        await account.close()
    }

    func testUnsignedAccountBlocksRelayBeforeOpeningTheSocket() async throws {
        let account = try HubAccount(origin: URL(string: "https://relay.invalid")!)
        let identity = P256.Signing.PrivateKey()
        let host = ApprovedHost(label: "Test", hubURL: URL(string: "https://relay.invalid")!,
            target: RemoteTarget(hostID: UUID().uuidString, runtimeID: UUID().uuidString),
            publicKey: identity.publicKey.x963Representation.base64URL, grantID: UUID().uuidString, grantVersion: 1)
        do {
            let socket = try await HubConnection.open(host: host, identity: identity, account: account) { _ in }
            await socket.close()
            XCTFail("Opened an unsigned relay")
        } catch RemoteConnectionError.authorizationBlocked {}
        await account.close()
    }

    func testEquivalentOriginsShareTheSameKeychainPartitionAndOriginHeader() async throws {
        let account = try HubAccount(origin: URL(string: "HTTPS://EXAMPLE.invalid:443/")!)
        let canonical = await account.origin
        XCTAssertEqual(canonical.absoluteString, "https://example.invalid")
        let local = try HubAccount(origin: URL(string: "http://LOCALHOST:80/")!, allowLoopbackHTTP: true)
        let loopback = await local.origin
        XCTAssertEqual(loopback.absoluteString, "http://localhost")
        XCTAssertThrowsError(try HubAccount(origin: URL(string: "https://example.invalid:0")!))
    }

    func testMiaoWalletSnapshotAndHubMapping() {
        XCTAssertEqual(
            HubAccount.walletOrigin(for: URL(string: "https://hub.miao.biz")!)?.absoluteString,
            "https://miao.biz"
        )
        XCTAssertNil(HubAccount.walletOrigin(for: URL(string: "https://hub.mtty.dev")!))

        let limited = MiaoWalletSnapshot(
            providerID: "miao-cn",
            displayName: "miao.biz 余额",
            baseURL: "https://miao.biz/v1",
            apiType: "openai",
            apiKey: "sk-test",
            models: ["deepseek-v4-1-flash-261214", "glm-5.4"],
            userName: "dingzg",
            currency: "CNY",
            used: 12.5,
            limit: 100.0,
            topupURL: "https://miao.biz/zh/account/topup/"
        )
        XCTAssertEqual(limited.currencySymbol, "¥")
        XCTAssertEqual(limited.remaining, 87.5)
        XCTAssertEqual(limited.headlineLabel, "可用余额")
        XCTAssertEqual(limited.formattedHeadlineAmount, "¥87.50")
        XCTAssertEqual(limited.detailSummary, "已用 ¥12.50 / 总额度 ¥100.00")

        let payg = MiaoWalletSnapshot(
            providerID: "miao-cn",
            displayName: "miao.biz 余额",
            baseURL: "https://miao.biz/v1",
            apiType: "openai",
            apiKey: "sk-test",
            models: ["deepseek-v4-1-flash-261214"],
            userName: "dingzg",
            currency: "CNY",
            used: 3.25,
            limit: nil,
            topupURL: "https://miao.biz/zh/account/topup/"
        )
        XCTAssertNil(payg.remaining)
        XCTAssertEqual(payg.headlineLabel, "累计已用")
        XCTAssertEqual(payg.formattedHeadlineAmount, "¥3.25")
    }

    func testPricingWindowPeakAndOffPeakSchedule() {
        let iso = ISO8601DateFormatter()
        let morningPeak = MiaoPricingWindow.current(at: iso.date(from: "2026-12-24T02:30:00Z")!)
        XCTAssertTrue(morningPeak.isPeak)
        XCTAssertEqual(morningPeak.shortLabel, "峰")
        XCTAssertEqual(morningPeak.nextChangeText, "12:00 切谷时")

        let lunchOffPeak = MiaoPricingWindow.current(at: iso.date(from: "2026-12-24T04:15:00Z")!)
        XCTAssertFalse(lunchOffPeak.isPeak)
        XCTAssertEqual(lunchOffPeak.shortLabel, "谷")
        XCTAssertEqual(lunchOffPeak.badgeLabel, "谷时·半价")
        XCTAssertEqual(lunchOffPeak.nextChangeText, "14:00 切峰时")

        let afternoonPeak = MiaoPricingWindow.current(at: iso.date(from: "2026-12-24T09:30:00Z")!)
        XCTAssertTrue(afternoonPeak.isPeak)
        XCTAssertEqual(afternoonPeak.nextChangeText, "18:00 切谷时")

        let weekend = MiaoPricingWindow.current(at: iso.date(from: "2026-12-26T02:00:00Z")!)
        XCTAssertFalse(weekend.isPeak)
        XCTAssertEqual(weekend.nextChangeText, "周一 09:00 切峰时")
    }

    func testChatSyncWireShapeNormalizesUUIDsAndDecodesAliases() throws {
        let group = HubChatGroupSync(
            id: "11111111-2222-3333-4444-555555555555",
            name: "工作",
            createdAt: 1000,
            updatedAt: 2000
        )
        let session = HubChatSessionSync(
            id: "550E8400-E29B-41D4-A716-446655440000",
            title: "跨设备同步测试",
            groupId: "11111111-2222-3333-4444-555555555555",
            createdAt: 1000,
            updatedAt: 3000,
            lastInputAt: 2500,
            messages: [
                HubChatMessageSync(id: "AAAA-BBBB", role: "user", text: "你好"),
            ]
        )
        XCTAssertEqual(session.id, "550e8400-e29b-41d4-a716-446655440000")
        XCTAssertEqual(session.messages.first?.id, "aaaa-bbbb")

        let encoded = try JSONEncoder().encode(session)
        let decoded = try JSONDecoder().decode(HubChatSessionSync.self, from: encoded)
        XCTAssertEqual(decoded, session)

        let rawResponse = """
        {
          "serverTime": 9000,
          "groups": [{"id":"11111111-2222-3333-4444-555555555555","name":"工作","createdAt":1000,"updatedAt":2000}],
          "sessions": [{"id":"550E8400-E29B-41D4-A716-446655440000","title":"来自安卓","groupID":"11111111-2222-3333-4444-555555555555","createdAt":1000,"updatedAt":4000,"messages":[{"id":"m1","role":"user","text":"hi"}]}]
        }
        """
        let result = try JSONDecoder().decode(HubChatSyncResult.self, from: Data(rawResponse.utf8))
        XCTAssertEqual(result.serverTime, 9000)
        XCTAssertEqual(result.groups, [group])
        XCTAssertEqual(result.sessions.first?.id, "550e8400-e29b-41d4-a716-446655440000")
        XCTAssertEqual(result.sessions.first?.groupId, "11111111-2222-3333-4444-555555555555")
    }

    func testChatMessageFileBlobsRoundTripAndBackwardCompatibility() throws {
        let withBlobs = HubChatMessageSync(
            id: "M-BLOB",
            role: "assistant",
            text: "已生成文件",
            files: ["上海速览.md"],
            fileBlobs: ["上海速览.md": "IyDkuIrmtbc="]
        )
        let encoded = try JSONEncoder().encode(withBlobs)
        let decoded = try JSONDecoder().decode(HubChatMessageSync.self, from: encoded)
        XCTAssertEqual(decoded.fileBlobs, ["上海速览.md": "IyDkuIrmtbc="])
        XCTAssertEqual(decoded.files, ["上海速览.md"])

        let plain = HubChatMessageSync(id: "m-plain", role: "user", text: "hi")
        let plainData = try JSONEncoder().encode(plain)
        let plainObj = try XCTUnwrap(JSONSerialization.jsonObject(with: plainData) as? [String: Any])
        XCTAssertNil(plainObj["fileBlobs"])
        let decodedPlain = try JSONDecoder().decode(HubChatMessageSync.self, from: plainData)
        XCTAssertTrue(decodedPlain.fileBlobs.isEmpty)
        XCTAssertTrue(decodedPlain.fileRefs.isEmpty)
        XCTAssertNil(plainObj["fileRefs"])

        let sha = String(repeating: "a", count: 64)
        let withRefs = HubChatMessageSync(
            id: "m-ref",
            role: "assistant",
            text: "PDF ready",
            files: ["report.pdf"],
            fileRefs: ["report.pdf": sha]
        )
        let refDecoded = try JSONDecoder().decode(HubChatMessageSync.self, from: try JSONEncoder().encode(withRefs))
        XCTAssertEqual(refDecoded.fileRefs, ["report.pdf": sha])
    }

    func testChatMessageCreatedAtMsRoundTripAndLegacyCompatibility() throws {
        let stamped = HubChatMessageSync(
            id: "m-time",
            role: "user",
            text: "几点了",
            createdAtMs: 1_720_000_000_000
        )
        let decoded = try JSONDecoder().decode(HubChatMessageSync.self, from: try JSONEncoder().encode(stamped))
        XCTAssertEqual(decoded.createdAtMs, 1_720_000_000_000)

        let legacy = try JSONDecoder().decode(HubChatMessageSync.self, from: Data(#"{"id":"m-legacy","role":"user","text":"hi"}"#.utf8))
        XCTAssertNil(legacy.createdAtMs)

        let plain = HubChatMessageSync(id: "m-plain", role: "user", text: "hi")
        let plainObj = try XCTUnwrap(JSONSerialization.jsonObject(with: try JSONEncoder().encode(plain)) as? [String: Any])
        XCTAssertNil(plainObj["createdAtMs"])
    }
}
