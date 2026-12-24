import Foundation

struct ServiceError: Error {
    let code: String
    var status = 0
    init(_ code: String, status: Int = 0) { self.code = code; self.status = status }
    /// The server uses the same reply for a rejected account token and a missing permission.
    var mayRejectToken: Bool { status == 401 || status == 403 && code == "access_denied" }
    /// Password attempts wait up to 15 minutes, much longer than other limited requests.
    var forPassword: ServiceError { status == 429 ? ServiceError("sign_in_limited", status: status) : self }
}

final class CommunityTransport: NSObject, URLSessionTaskDelegate {
    private(set) lazy var http = session(silence: 12)
    /// Files take long, so only a transfer that stops moving fails soon.
    private lazy var files = session(silence: 30, total: 2 * 60 * 60)

    private func session(silence: TimeInterval, total: TimeInterval? = nil) -> URLSession {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.httpCookieStorage = nil
        configuration.httpShouldSetCookies = false
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        configuration.timeoutIntervalForRequest = silence
        if let total { configuration.timeoutIntervalForResource = total }
        return URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }

    static func origin(_ input: String, debugLoopback: Bool) throws -> String {
        let value = input.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !value.isEmpty, !value.contains("\\"), !value.contains(where: \.isWhitespace),
              var parts = URLComponents(string: value.contains("://") ? value : "https://" + value),
              let host = parts.host?.lowercased(), !host.isEmpty, parts.user == nil, parts.password == nil,
              ["", "/"].contains(parts.percentEncodedPath), parts.query == nil, parts.fragment == nil,
              let scheme = parts.scheme?.lowercased(),
              scheme == "https" || (scheme == "http" && debugLoopback && ["localhost", "127.0.0.1", "[::1]"].contains(host))
        else { throw ServiceError("invalid_server") }
        parts.scheme = scheme
        parts.host = host
        parts.path = ""
        if parts.port == (scheme == "https" ? 443 : 80) { parts.port = nil }
        guard let url = parts.url else { throw ServiceError("invalid_server") }
        return url.absoluteString
    }

    private func request(_ origin: String, _ path: String, method: String, cookie: String?, bearer: String?) throws -> URLRequest {
        guard let resource = URLComponents(string: path), resource.path.hasPrefix("/api/"),
              !resource.path.contains(".."), resource.fragment == nil,
              let url = URL(string: origin + path) else {
            throw ServiceError("invalid_request")
        }
        var request = URLRequest(url: url)
        request.httpMethod = method
        request.setValue(origin, forHTTPHeaderField: "Origin")
        request.setValue(cookie, forHTTPHeaderField: "Cookie")
        if let bearer { request.setValue("Bearer " + bearer, forHTTPHeaderField: "Authorization") }
        return request
    }

    @discardableResult
    private func accepted(_ response: URLResponse, _ data: @autoclosure () -> Data) throws -> HTTPURLResponse {
        guard let response = response as? HTTPURLResponse else { throw ServiceError("network_error") }
        guard (200..<300).contains(response.statusCode) else {
            struct Failure: Decodable { let code: String }
            throw ServiceError((try? JSONDecoder().decode(Failure.self, from: data()).code) ?? "service_unavailable", status: response.statusCode)
        }
        return response
    }

    func exchange(_ origin: String, _ path: String, body: [String: Any]? = nil, method: String? = nil,
                  cookie: String? = nil, bearer: String? = nil) async throws -> (Data, HTTPURLResponse) {
        var request = try request(origin, path, method: method ?? (body == nil ? "GET" : "POST"), cookie: cookie, bearer: bearer)
        if let body {
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
            request.httpBody = try JSONSerialization.data(withJSONObject: body)
        }
        let (data, response) = try await http.data(for: request)
        return (data, try accepted(response, data))
    }

    func upload(_ origin: String, _ path: String, file: String, size: Int64, cookie: String, bearer: String?,
                progress: @escaping @MainActor (Int64) -> Void) async throws {
        let request = try request(origin, path, method: "PUT", cookie: cookie, bearer: bearer)
        let transfer = FileTransfer(size: size, bytes: \.countOfBytesSent, progress: progress)
        let (data, response) = try await files.upload(for: request, fromFile: URL(filePath: file), delegate: transfer)
        try accepted(response, data)
    }

    func download(_ origin: String, _ path: String, to file: String, size: Int64, cookie: String, bearer: String?,
                  progress: @escaping @MainActor (Int64) -> Void) async throws {
        let request = try request(origin, path, method: "GET", cookie: cookie, bearer: bearer)
        let transfer = FileTransfer(size: size, bytes: \.countOfBytesReceived, progress: progress)
        let (received, response) = try await files.download(for: request, delegate: transfer)
        defer { try? FileManager.default.removeItem(at: received) }
        try accepted(response, (try? Data(contentsOf: received)) ?? Data())
        do { try FileManager.default.moveItem(at: received, to: URL(filePath: file)) }
        catch { throw ServiceError("fileNotSaved") }
    }

    func events(origin: String, ticket: String) throws -> URLSessionWebSocketTask {
        guard let url = URL(string: "ws" + origin.dropFirst(4) + "/api/v1/events") else { throw ServiceError("invalid_server") }
        var request = URLRequest(url: url)
        request.setValue(origin, forHTTPHeaderField: "Origin")
        request.setValue("yapper.v1, yapper.ticket." + ticket, forHTTPHeaderField: "Sec-WebSocket-Protocol")
        return http.webSocketTask(with: request)
    }
}

func pathSegment(_ value: String) -> String {
    value.addingPercentEncoding(withAllowedCharacters: .alphanumerics) ?? ""
}
