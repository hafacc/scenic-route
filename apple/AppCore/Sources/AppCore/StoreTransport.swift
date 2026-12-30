import Foundation

/// The offline store's way to the network: an ephemeral `URLSession`, answering synchronously on
/// the core's thread.
///
/// Protomaps requests carry the site's origin, which the published key allows; Protomaps rejects a
/// request with no origin at all. An offline transport fails every request without one, which a
/// debug launch uses to check the map draws from the store alone.
public final class StoreTransport: Transport, @unchecked Sendable {
  /// The site's origin, sent with every Protomaps request.
  public static let basemapOrigin = "https://scenic.hafa.cc"
  /// The host basemap tiles come from.
  public static let basemapHost = "api.protomaps.com"

  private let session: URLSession
  private let offline: Bool

  /// A transport over `configuration`, by default an ephemeral one; `offline` fails every request.
  public init(configuration: URLSessionConfiguration = .ephemeral, offline: Bool = false) {
    let configuration = configuration
    configuration.urlCache = nil
    configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
    session = URLSession(configuration: configuration)
    self.offline = offline
  }

  private func request(_ url: String, method: String = "GET") throws -> URLRequest {
    guard !offline else { throw ScenicError.Fetch(path: url, reason: "offline") }
    guard let address = URL(string: url) else {
      throw ScenicError.Fetch(path: url, reason: "not a URL")
    }
    var request = URLRequest(url: address)
    request.httpMethod = method
    if address.host == Self.basemapHost {
      request.setValue(Self.basemapOrigin, forHTTPHeaderField: "Origin")
    }
    return request
  }

  /// GETs `url` into memory, waiting at most `timeoutMs` for the answer.
  public func get(url: String, timeoutMs: UInt32) throws -> HttpReply {
    var request = try request(url)
    request.timeoutInterval = TimeInterval(timeoutMs) / 1000
    let semaphore = DispatchSemaphore(value: 0)
    nonisolated(unsafe) var result: Result<HttpReply, Error> = .failure(URLError(.unknown))
    session.dataTask(with: request) { data, response, error in
      if let error {
        result = .failure(error)
      } else {
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        result = .success(
          HttpReply(status: UInt16(clamping: status), body: status == 200 ? data ?? Data() : Data())
        )
      }
      semaphore.signal()
    }.resume()
    semaphore.wait()
    do {
      return try result.get()
    } catch {
      throw ScenicError.Fetch(path: url, reason: error.localizedDescription)
    }
  }

  /// GETs `url` into the file `to`, reporting progress; the file is written only on a 200.
  /// `cancel` stops it, as leaving a region does.
  public func download(
    url: String, to: String, progress: ProgressListener?, cancel: DownloadCancel
  ) throws -> UInt16 {
    let request = try request(url)
    let watcher = DownloadWatcher(
      path: Self.dataPath(of: url), destination: URL(fileURLWithPath: to), listener: progress)
    let task = session.downloadTask(with: request)
    task.delegate = watcher
    cancel.onCancel(listener: TaskCanceller(task))
    task.resume()
    watcher.done.wait()
    if cancel.isCancelled() {
      throw ScenicError.Cancelled
    } else if let failure = watcher.failure {
      throw ScenicError.Fetch(path: url, reason: failure.localizedDescription)
    } else {
      return watcher.status
    }
  }

  /// The size a HEAD of `url` reports, or nil.
  public func size(url: String) -> UInt64? {
    guard var request = try? request(url, method: "HEAD") else { return nil }
    request.timeoutInterval = 15
    // A compressed answer carries no length.
    request.setValue("identity", forHTTPHeaderField: "Accept-Encoding")
    let semaphore = DispatchSemaphore(value: 0)
    nonisolated(unsafe) var size: UInt64?
    session.dataTask(with: request) { _, response, _ in
      if let response = response as? HTTPURLResponse, response.statusCode == 200,
        response.expectedContentLength >= 0
      {
        size = UInt64(response.expectedContentLength)
      }
      semaphore.signal()
    }.resume()
    semaphore.wait()
    return size
  }

  /// The data path a store URL names: what follows `d/<hash>/`, or the whole URL.
  static func dataPath(of url: String) -> String {
    if let range = url.range(of: "/d/"),
      let slash = url[range.upperBound...].firstIndex(of: "/")
    {
      return String(url[url.index(after: slash)...])
    } else {
      return url
    }
  }
}

/// Cancels a download task when the store stops it.
private final class TaskCanceller: CancelListener, @unchecked Sendable {
  private let task: URLSessionTask

  init(_ task: URLSessionTask) {
    self.task = task
  }

  func cancel() {
    task.cancel()
  }
}

/// Follows one download: reports its bytes and moves the finished file into place on a 200.
private final class DownloadWatcher: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
  let path: String
  let destination: URL
  let listener: ProgressListener?
  let done = DispatchSemaphore(value: 0)
  var status: UInt16 = 0
  var failure: Error?

  init(path: String, destination: URL, listener: ProgressListener?) {
    self.path = path
    self.destination = destination
    self.listener = listener
  }

  func urlSession(
    _ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData bytesWritten: Int64,
    totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64
  ) {
    listener?.progress(
      path: path, received: UInt64(totalBytesWritten),
      total: totalBytesExpectedToWrite > 0 ? UInt64(totalBytesExpectedToWrite) : nil)
  }

  func urlSession(
    _ session: URLSession, downloadTask: URLSessionDownloadTask,
    didFinishDownloadingTo location: URL
  ) {
    let code = (downloadTask.response as? HTTPURLResponse)?.statusCode ?? 0
    status = UInt16(clamping: code)
    guard code == 200 else { return }
    do {
      try FileManager.default.createDirectory(
        at: destination.deletingLastPathComponent(), withIntermediateDirectories: true)
      try? FileManager.default.removeItem(at: destination)
      try FileManager.default.moveItem(at: location, to: destination)
    } catch {
      failure = error
    }
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    if let error { failure = error }
    done.signal()
  }
}
