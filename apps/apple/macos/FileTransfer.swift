import Foundation

/// Follows one upload or download. A fast connection reports more often than anyone can see.
final class FileTransfer: NSObject, URLSessionTaskDelegate {
    private let size: Int64
    private let bytes: KeyPath<URLSessionTask, Int64>
    private let progress: @MainActor (Int64) -> Void
    private var observation: NSKeyValueObservation?
    private var shown: Int64 = 0

    init(size: Int64, bytes: KeyPath<URLSessionTask, Int64>, progress: @escaping @MainActor (Int64) -> Void) {
        self.size = size
        self.bytes = bytes
        self.progress = progress
    }

    func urlSession(_ session: URLSession, didCreateTask task: URLSessionTask) {
        // The async download call does not report progress to its delegate, but its task counts the bytes.
        observation = task.observe(bytes) { [weak self] task, _ in
            guard let self else { return }
            let count = task[keyPath: bytes]
            guard count >= size && shown < size || count - shown >= max(1, size / 100) else { return }
            shown = count
            Task { @MainActor [progress] in progress(count) }
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}
