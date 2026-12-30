import AuthenticationServices
import CryptoKit
import SwiftUI

/// Signing in and leaving on Tachyon's own pages, in a browser that covers the app.
enum Member {
    /// Nothing if the person closed the page. The link back into the app is worth nothing without
    /// a secret that never leaves it.
    @MainActor static func signIn(_ browser: WebAuthenticationSession) async throws -> Ticket? {
        let failed = APIError(status: 0, text: "ログインできませんでした。もう一度お試しください。")
        let verifier = SymmetricKey(size: .bits256).withUnsafeBytes { hex($0) }
        let begun: [String: String] = try await API.call("POST", "/v1/member/start", token: nil, body: ["challenge": hex(SHA256.hash(data: Data(verifier.utf8)))])
        guard let page = begun["url"].flatMap({ URL(string: $0) }) else { throw failed }
        guard let back = try await open(page, browser) else { return nil }
        let items = URLComponents(url: back, resolvingAgainstBaseURL: false)?.queryItems
        guard let code = items?.first(where: { $0.name == "code" })?.value else { throw failed }
        var ticket: Ticket = try await API.call("POST", "/v1/member/finish", token: nil, body: ["code": code, "verifier": verifier])
        ticket.by = .tachyon
        return ticket
    }

    /// The page on which a member leaves for good. Returns once it is closed, whatever they did there.
    @MainActor static func openAccount(_ browser: WebAuthenticationSession, token: String?) async throws {
        let reply: [String: String] = try await API.call("GET", "/v1/member/account", token: token)
        guard let page = reply["url"].flatMap({ URL(string: $0) }) else { throw APIError(status: 0, text: "開けませんでした。もう一度お試しください。") }
        _ = try await open(page, browser)
    }

    @MainActor private static func open(_ page: URL, _ browser: WebAuthenticationSession) async throws -> URL? {
        do {
            return try await browser.authenticate(using: page, callback: .customScheme("musubi"), preferredBrowserSession: nil, additionalHeaderFields: [:])
        } catch let error as ASWebAuthenticationSessionError where error.code == .canceledLogin { return nil }
    }

    private static func hex(_ bytes: some Sequence<UInt8>) -> String { bytes.map { String(format: "%02x", $0) }.joined() }
}
