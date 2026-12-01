import Foundation

/// The data sources About credits, exported from the web's credits.ts.
public struct Credits: Decodable, Sendable {
  /// One source: a label over its detail, which is license wording and stays verbatim.
  public struct Source: Decodable, Hashable, Sendable {
    /// What the source gives, "Street trees".
    public let label: String
    /// Who publishes it and under what terms.
    public let detail: String
    /// The license file the site serves for it, relative to the site's root.
    public let license: String?

    /// The license file's address on the site.
    public var licenseURL: URL? {
      license.flatMap { URL(string: "https://scenic.hafa.cc/\($0)") }
    }
  }

  /// Each region's own sources.
  public let regions: [String: [Source]]
  /// The sources every region shares.
  public let shared: [Source]

  /// Reads the bundled credits.json.
  public static func load(from url: URL) throws -> Credits {
    try JSONDecoder().decode(Credits.self, from: Data(contentsOf: url))
  }

  /// A region's sources, then the shared ones, as the web's About lists them.
  public func sources(for region: String) -> [Source] {
    (regions[region] ?? []) + shared
  }
}
