import Foundation

public enum SharedLink {
  public static let urlLimit = 32 * 1024
  public static let titleLimit = 300

  public enum Refusal: Error, Equatable, Sendable {
    case notWeb
    case tooLong
  }

  public static func check(_ text: String) -> Result<URL, Refusal> {
    let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
    guard trimmed.utf8.count <= urlLimit else { return .failure(.tooLong) }
    guard var components = URLComponents(string: trimmed), let scheme = components.scheme?.lowercased(),
          scheme == "http" || scheme == "https", let host = components.host, !host.isEmpty
    else { return .failure(.notWeb) }
    components.scheme = scheme
    components.user = nil
    components.password = nil
    guard let url = components.url else { return .failure(.notWeb) }
    return .success(url)
  }

  public static func sendable(_ text: String?) -> URL? {
    guard let text, case .success(let url) = check(text) else { return nil }
    return url
  }

  public static func title(_ text: String) -> String {
    SystemText.label(text, limit: titleLimit)
  }
}
