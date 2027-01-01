import Foundation

struct APIError: LocalizedError {
    let status: Int
    let text: String
    /// A signed device list that proves what the server says.
    var list: String?
    /// It never reached the server.
    var unsent = false
    var errorDescription: String? { text }
}

struct Empty: Codable, Sendable {}

struct API: Sendable {
    /// Override for development with the launch argument `-server http://...`.
    /// A build for a real phone has the address in `ChatServer`: `https://...`, or a host and port for plain HTTP.
    static let base: URL = {
        let built = (Bundle.main.object(forInfoDictionaryKey: "ChatServer") as? String).flatMap { $0.isEmpty ? nil : $0.contains("://") ? $0 : "http://" + $0 }
        return URL(string: UserDefaults.standard.string(forKey: "server") ?? built ?? "http://localhost:8787")!
    }()

    static func decoder() -> JSONDecoder {
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        return decoder
    }

    static func request(_ path: String, token: String?) -> URLRequest {
        var request = URLRequest(url: URL(string: base.absoluteString + path)!)
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        return request
    }

    static func call<Reply: Decodable & Sendable>(
        _ method: String = "GET", _ path: String, token: String?, body: (any Encodable & Sendable)? = nil,
        as: Reply.Type = Reply.self
    ) async throws -> Reply {
        var request = request(path, token: token)
        request.httpMethod = method
        if let body {
            let encoder = JSONEncoder()
            encoder.keyEncodingStrategy = .convertToSnakeCase
            request.httpBody = try encoder.encode(body)
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        let data = try await answer(to: request)
        return try decoder().decode(Reply.self, from: data)
    }

    /// Bytes as they are.
    static func upload(_ data: Data, _ path: String, token: String?) async throws {
        var request = request(path, token: token)
        (request.httpMethod, request.httpBody) = ("PUT", data)
        request.setValue("application/octet-stream", forHTTPHeaderField: "Content-Type")
        _ = try await answer(to: request)
    }
    static func fetch(_ path: String, token: String?) async throws -> Data { try await answer(to: request(path, token: token)) }

    /// Bytes for a question in JSON.
    static func fetch(_ path: String, token: String?, for question: some Encodable) async throws -> Data {
        var request = request(path, token: token)
        (request.httpMethod, request.httpBody) = ("POST", try JSONEncoder().encode(question))
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        return try await answer(to: request)
    }

    private static func answer(to request: URLRequest) async throws -> Data {
        let (data, response): (Data, URLResponse)
        do {
            (data, response) = try await URLSession.shared.data(for: request)
        } catch let error as URLError {
            if error.code == .cancelled { throw CancellationError() }
            let unsent: Set<URLError.Code> = [.notConnectedToInternet, .cannotFindHost, .cannotConnectToHost, .dnsLookupFailed, .dataNotAllowed]
            throw APIError(status: 0, text: "サーバーにつながりません。通信状況を確認してください。", unsent: unsent.contains(error.code))
        }
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        guard (200..<300).contains(status) else {
            let reply = try? JSONDecoder().decode([String: String].self, from: data)
            throw APIError(status: status, text: reply?["error"] ?? "うまくいきませんでした（\(status)）", list: reply?["list"])
        }
        return data
    }
}
