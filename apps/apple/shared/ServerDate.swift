import Foundation

/// The server leaves out the fraction of a second when it is zero.
func serverDate(_ timestamp: String) -> Date? {
    (try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(timestamp))
        ?? (try? Date.ISO8601FormatStyle().parse(timestamp))
}
