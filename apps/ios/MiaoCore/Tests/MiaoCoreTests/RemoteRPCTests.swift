import XCTest
@testable import MiaoCore

final class RemoteRPCTests: XCTestCase {
    func testChunksAreAppliedOnlyAfterCompleteOrderedTransfer() throws {
        let transfer = UUID().uuidString
        let response = Data("{\"version\":1,\"type\":\"result\",\"requestID\":\"test\",\"data\":null}".utf8)
        var assembler = ResponseAssembler()
        XCTAssertNil(try assembler.append(chunk(transfer, 0, 2, response.prefix(20))))
        XCTAssertEqual(try assembler.append(chunk(transfer, 1, 2, response.dropFirst(20))), response)
        XCTAssertEqual(try assembler.append(response), response)
        let decoded = try JSONDecoder().decode(RemoteResponse.self, from: response)
        XCTAssertEqual(decoded.data, .null)
    }

    func testRejectsMixedTransfersDuplicateChunksAndUnexpectedInterleaving() throws {
        let transfer = UUID().uuidString
        var mixed = ResponseAssembler()
        _ = try mixed.append(chunk(transfer, 0, 2, Data([1])))
        XCTAssertThrowsError(try mixed.append(chunk(UUID().uuidString, 1, 2, Data([2]))))
        var replay = ResponseAssembler()
        let first = try chunk(transfer, 0, 2, Data([1]))
        _ = try replay.append(first)
        XCTAssertThrowsError(try replay.append(first))
        var interleaved = ResponseAssembler()
        _ = try interleaved.append(first)
        XCTAssertThrowsError(try interleaved.append(Data("{\"version\":1,\"type\":\"result\"}".utf8)))
    }

    func testRejectsUnboundedTransfersMalformedBase64AndProtocolVersions() throws {
        var assembler = ResponseAssembler()
        XCTAssertThrowsError(try assembler.append(chunk(UUID().uuidString, 0, 129, Data([1]))))
        XCTAssertThrowsError(try assembler.append(Data("{\"version\":2,\"type\":\"result\"}".utf8)))
        XCTAssertThrowsError(try decodeBase64URL("AA=="))
        XCTAssertThrowsError(try decodeBase64URL("A"))
        XCTAssertThrowsError(try assembler.append(chunk(UUID().uuidString, 0, 1, Data(repeating: 1, count: 64 * 1024 + 1))))
    }

    func testTypedJSONRoundTripRetainsUnknownFieldsAndUnicode() throws {
        let value = JSONValue.object(["new-field": .array([.null, .bool(true), .number(42), .string("语音 draft 🎙️")])])
        XCTAssertEqual(try JSONDecoder().decode(JSONValue.self, from: JSONEncoder().encode(value)), value)
    }

    func testHostCapabilitiesAdvertiseOnlyWhatTheHostDeclares() {
        let value = JSONValue.object([
            "protocol": .number(1),
            "features": .array([.string("attachments"), .string("file-search")]),
            "commands": .array([
                .object(["name": .string("compact"), "description": .string("压缩上下文")]),
                .string("review"),
            ]),
            "maxPromptCharacters": .number(120_000),
            "maxAttachmentBytes": .number(65_536),
            "session-activity": .bool(true),
        ])
        let capabilities = HostCapabilities(value)
        XCTAssertEqual(capabilities.protocolVersion, 1)
        XCTAssertTrue(capabilities.supportsAttachments)
        XCTAssertTrue(capabilities.supportsFileSearch)
        XCTAssertTrue(capabilities.supportsSessionActivity)
        XCTAssertEqual(capabilities.commands.map(\.name), ["compact", "review"])
        XCTAssertEqual(capabilities.commands.first?.description, "压缩上下文")
        XCTAssertEqual(capabilities.maxPromptCharacters, 120_000)
        XCTAssertEqual(capabilities.maxAttachmentBytes, 65_536)
        XCTAssertEqual(HostCapabilities(.object([:])), .legacy)
    }

    func testUploadRequestEncodingDoesNotEscapeBase64Slashes() throws {
        // 0xFF bytes encode as `////` in base64; escaping `/` would double the payload
        // and exceed HubConnection's 128 KiB plaintext frame cap.
        let chunk = Data(repeating: 0xFF, count: 90 * 1024)
        let request = RemoteRequest(
            requestID: UUID().uuidString.lowercased(),
            hostID: UUID().uuidString.lowercased(),
            runtimeID: UUID().uuidString.lowercased(),
            grantID: UUID().uuidString.lowercased(),
            grantVersion: 1,
            method: .sessionUpload,
            sessionID: "mtty:pane:12345678-1234-1234-1234-1234567890ab",
            projectID: nil,
            operationID: UUID().uuidString.lowercased(),
            payload: .object([
                "uploadID": .string("up_" + String(repeating: "a", count: 32)),
                "name": .string("高等数学教程 上册 上海大学理学院数学系编,2005_ (z-library.sk, 1lib.sk, z-lib.sk).pdf"),
                "mimeType": .string("application/pdf"),
                "offset": .number(92_160),
                "totalBytes": .number(25_000_000),
                "data": .string(chunk.base64EncodedString()),
                "done": .bool(false),
            ])
        )
        let encoded = try HubConnection.encodeRequest(request)
        XCTAssertLessThanOrEqual(encoded.count, 128 * 1024)
        let text = String(decoding: encoded, as: UTF8.self)
        XCTAssertFalse(text.contains("\\/"))
    }

    func testOneShotContinuationIgnoresDuplicateResumesAndPreInstallResume() async {
        // Case 1: duplicate resumes after install must not crash and must return the first value.
        let gate1 = HubConnection.OneShotContinuation<Bool>()
        let firstResult = await withCheckedContinuation { continuation in
            gate1.install(continuation)
            gate1.resume(returning: true)
            gate1.resume(returning: false)
            gate1.resume(returning: false)
        }
        XCTAssertTrue(firstResult)

        // Case 2: resume arriving before install (e.g. cancellation race) still delivers once.
        let gate2 = HubConnection.OneShotContinuation<Bool>()
        gate2.resume(returning: false)
        gate2.resume(returning: true)
        let secondResult = await withCheckedContinuation { continuation in
            gate2.install(continuation)
        }
        XCTAssertFalse(secondResult)
    }

    private func chunk(_ transferID: String, _ index: Int, _ total: Int, _ value: Data) throws -> Data {
        try JSONSerialization.data(withJSONObject: ["version": 1, "type": "chunk", "transferID": transferID,
                                                    "index": index, "total": total, "payload": value.base64URL])
    }
}
