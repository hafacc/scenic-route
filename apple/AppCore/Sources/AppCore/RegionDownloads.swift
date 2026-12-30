import Foundation
import Observation

/// One region's download job as the settings rows show it.
public struct DownloadProgress: Equatable, Sendable {
  /// Bytes received so far across the job's files.
  public var received: UInt64
  /// The job's bytes in all, as far as is known.
  public var total: UInt64
  /// Whether the job brings a downloaded region up to date rather than downloading it first.
  public var update: Bool
  /// Whether the job waits for Wi-Fi.
  public var wifiOnly: Bool

  /// A job's state.
  public init(received: UInt64, total: UInt64, update: Bool, wifiOnly: Bool) {
    self.received = received
    self.total = total
    self.update = update
    self.wifiOnly = wifiOnly
  }
}

/// "Download this region": the background job that fetches a region's files and hands each to the
/// store, which pins it.
///
/// The files come from ``Store/downloadList(region:nowMs:)`` and are fetched by a background
/// `URLSession`, so a download goes on while the app is suspended; each finished file is given to
/// ``Store/adopt(region:item:file:)``. A file already on disk is never listed, so running the job
/// again resumes an interrupted one. When a job's last file lands the store adopts a waiting unit
/// map, if every downloaded region is now complete under it.
@MainActor
@Observable
public final class RegionDownloads {
  /// The background session's identifier.
  nonisolated public static let sessionIdentifier = "cc.hafa.scenic.download"

  /// The jobs running, by region.
  public private(set) var running: [String: DownloadProgress] = [:]
  /// The downloaded regions, as the store last said.
  public private(set) var downloaded: [RegionDownload] = []

  @ObservationIgnored private let store: Store
  @ObservationIgnored private let worker: DownloadWorker
  @ObservationIgnored private var reloads = 0

  /// The job over `store`; reconnects to the files a previous launch left downloading.
  public init(store: Store) {
    self.store = store
    worker = DownloadWorker(store: store)
    worker.changed = { [weak self] running, finished in
      Task { @MainActor in self?.publish(running, finished: finished) }
    }
    worker.reconnect()
    reload()
  }

  /// Hands the system's completion handler for background events to the session; called at once
  /// when the session delivered them before the handler came.
  public func handleBackgroundEvents(completion: @escaping @Sendable () -> Void) {
    worker.handBackgroundCompletion(completion)
  }

  /// Starts downloading `region`, unless it already is; `update` marks a downloaded region's catch-up.
  public func start(_ region: String, wifiOnly: Bool, update: Bool = false) {
    guard running[region] == nil, let job = worker.claim(region, wifiOnly: wifiOnly, update: update)
    else { return }
    running[region] = DownloadProgress(received: 0, total: 0, update: update, wifiOnly: wifiOnly)
    let worker = worker
    Task.detached { worker.start(region, job: job, wifiOnly: wifiOnly, update: update) }
  }

  /// Stops a region's job; a first download is forgotten, an update waits for the next refresh.
  public func cancel(_ region: String) {
    stop(region, forget: running[region].map { !$0.update } ?? false)
  }

  /// Stops a region's job and forgets its download; its files fall back under the caps.
  public func remove(_ region: String) {
    // A read already under way would bring it back.
    reloads += 1
    downloaded.removeAll { $0.region == region }
    stop(region, forget: true)
  }

  private func stop(_ region: String, forget: Bool) {
    running[region] = nil
    // Released here, in the order of the taps, so a Download right after starts a job of its own.
    worker.release(region, forget: forget)
    let worker = worker
    Task.detached { worker.stop(region) }
  }

  /// Re-reads the downloaded regions from the store, off the main thread.
  public func reload() {
    reloads += 1
    let (request, store) = (reloads, store)
    Task.detached {
      let downloaded = store.downloads()
      await MainActor.run {
        if request == self.reloads { self.downloaded = downloaded }
      }
    }
  }

  private func publish(_ snapshot: [String: DownloadProgress], finished: Bool) {
    running = snapshot
    if finished { reload() }
  }
}

/// A file the background session fetches, carried in its task's description.
private struct DownloadTask: Codable {
  let region: String
  let job: UUID
  let path: String
  let hash: String
  let url: String
  let update: Bool
  let wifiOnly: Bool

  var item: DownloadItem { DownloadItem(path: path, hash: hash, url: url) }
}

/// The background session and its delegate; everything here runs off the main thread.
private final class DownloadWorker: NSObject, URLSessionDownloadDelegate, @unchecked Sendable {
  private struct Job {
    let id: UUID
    var expected: [Int: UInt64] = [:]
    var received: [Int: UInt64] = [:]
    var open: Set<Int> = []
    let update: Bool
    let wifiOnly: Bool
  }

  private let store: Store
  private let lock = NSLock()
  // Held while a region is pinned or unpinned, which reads the store, so `lock` stays brief.
  private let pinLock = NSLock()
  // Guarded by `lock`, as are `forgotten`, the regions whose download was stopped and forgotten;
  // `reconnected`, whether the tasks a previous launch left are known; and the background events'
  // completion handler, with whether the events were delivered before it came.
  private var jobs: [String: Job] = [:]
  private var forgotten: Set<String> = []
  private var reconnected = false
  private var backgroundCompletion: (@Sendable () -> Void)?
  private var eventsDelivered = false
  private var lastPublished = Date.distantPast
  private lazy var session: URLSession = {
    let configuration = URLSessionConfiguration.background(
      withIdentifier: RegionDownloads.sessionIdentifier)
    configuration.isDiscretionary = false
    configuration.sessionSendsLaunchEvents = true
    let queue = OperationQueue()
    queue.maxConcurrentOperationCount = 1
    return URLSession(configuration: configuration, delegate: self, delegateQueue: queue)
  }()

  /// Hears each change of the running jobs, and whether a job just ended.
  var changed: (@Sendable ([String: DownloadProgress], Bool) -> Void)?

  init(store: Store) {
    self.store = store
  }

  private static func now() -> Int64 { Int64(Date.now.timeIntervalSince1970 * 1000) }

  private func snapshot() -> [String: DownloadProgress] {
    jobs.mapValues { job in
      DownloadProgress(
        received: job.received.values.reduce(0, +), total: job.expected.values.reduce(0, +),
        update: job.update, wifiOnly: job.wifiOnly)
    }
  }

  private func publish(finished: Bool) {
    let snapshot = lock.withLock { () -> [String: DownloadProgress]? in
      guard finished || Date.now.timeIntervalSince(lastPublished) > 0.25 else { return nil }
      lastPublished = .now
      return self.snapshot()
    }
    if let snapshot { changed?(snapshot, finished) }
  }

  /// Takes the system's handler for the session's background events, calling it at once if
  /// they were all delivered already.
  func handBackgroundCompletion(_ completion: @escaping @Sendable () -> Void) {
    let now = lock.withLock { () -> Bool in
      if eventsDelivered {
        eventsDelivered = false
        return true
      } else {
        backgroundCompletion = completion
        return false
      }
    }
    if now { DispatchQueue.main.async { completion() } }
  }

  /// Picks up the tasks a previous launch started; a region a new job claimed first drops them.
  /// A job whose last task ended before this ran ends here.
  func reconnect() {
    session.getAllTasks { [self] tasks in
      let (stale, ended) = lock.withLock { () -> ([URLSessionTask], [String]) in
        reconnected = true
        var stale: [URLSessionTask] = []
        for task in tasks {
          guard let file = Self.file(of: task) else { continue }
          var job =
            jobs[file.region]
            ?? Job(id: file.job, update: file.update, wifiOnly: file.wifiOnly)
          if job.id == file.job {
            job.expected[task.taskIdentifier] = UInt64(max(0, task.countOfBytesExpectedToReceive))
            job.received[task.taskIdentifier] = UInt64(max(0, task.countOfBytesReceived))
            job.open.insert(task.taskIdentifier)
            jobs[file.region] = job
          } else {
            stale.append(task)
          }
        }
        let ended = jobs.filter { $0.value.open.isEmpty }.map(\.key)
        for region in ended { jobs[region] = nil }
        return (stale, ended)
      }
      for task in stale { task.cancel() }
      for region in ended { finish(region) }
      publish(finished: true)
    }
  }

  /// Claims `region` for a new job, returning its id; nil when a job holds it already.
  func claim(_ region: String, wifiOnly: Bool, update: Bool) -> UUID? {
    lock.withLock {
      if jobs[region] == nil {
        let id = UUID()
        jobs[region] = Job(id: id, update: update, wifiOnly: wifiOnly)
        forgotten.remove(region)
        return id
      } else {
        return nil
      }
    }
  }

  /// Ends the job holding `region`; `forget` unpins the region once nothing claims it again.
  func release(_ region: String, forget: Bool) {
    lock.withLock {
      jobs[region] = nil
      if forget {
        forgotten.insert(region)
      } else {
        forgotten.remove(region)
      }
    }
  }

  /// Runs the job `id` claimed: pins the region, lists its missing files and starts them.
  func start(_ region: String, job id: UUID, wifiOnly: Bool, update: Bool) {
    let pinned = pinLock.withLock { () -> Bool in
      let held = lock.withLock { jobs[region]?.id == id }
      if held { store.pinRegion(region: region, wifiOnly: wifiOnly) }
      return held
    }
    guard pinned else { return publish(finished: true) }
    let items: [DownloadItem]
    do {
      items = try store.downloadList(region: region, nowMs: Self.now())
    } catch {
      OfflineStore.log("download \(region) failed: \(error)")
      let held = lock.withLock { () -> Bool in
        let held = jobs[region]?.id == id
        if held { jobs[region] = nil }
        return held
      }
      if held { finish(region) } else { abandon(region) }
      return
    }
    let sizes = Self.sizes(items)
    var job = Job(id: id, update: update, wifiOnly: wifiOnly)
    var tasks: [URLSessionDownloadTask] = []
    for (item, size) in zip(items, sizes) {
      guard let url = URL(string: item.url) else { continue }
      var request = URLRequest(url: url)
      request.allowsExpensiveNetworkAccess = !wifiOnly
      let task = session.downloadTask(with: request)
      let file = DownloadTask(
        region: region, job: id, path: item.path, hash: item.hash, url: item.url, update: update,
        wifiOnly: wifiOnly)
      task.taskDescription = String(decoding: try! JSONEncoder().encode(file), as: UTF8.self)
      job.expected[task.taskIdentifier] = size
      job.received[task.taskIdentifier] = 0
      job.open.insert(task.taskIdentifier)
      tasks.append(task)
    }
    // A stop during the size pass took the claim back, and its tasks never start.
    let held = lock.withLock { () -> Bool in
      let held = jobs[region]?.id == id
      if held { jobs[region] = tasks.isEmpty ? nil : job }
      return held
    }
    if !held {
      for task in tasks { task.cancel() }
      abandon(region)
    } else if tasks.isEmpty {
      OfflineStore.log("download \(region) started: 0 files")
      finish(region)
    } else {
      OfflineStore.log("download \(region) started: \(tasks.count) files")
      publish(finished: true)
      for task in tasks { task.resume() }
    }
  }

  /// Cancels the region's tasks that belong to no live job, and unpins it if it was forgotten.
  func stop(_ region: String) {
    session.getAllTasks { [self] tasks in
      let live = lock.withLock { jobs[region]?.id }
      for task in tasks {
        if let file = Self.file(of: task), file.region == region, file.job != live {
          task.cancel()
        }
      }
    }
    abandon(region)
  }

  private func abandon(_ region: String) {
    pinLock.withLock {
      if lock.withLock({ jobs[region] == nil && forgotten.contains(region) }) {
        store.unpinRegion(region: region)
      }
    }
    publish(finished: true)
  }

  // Each file's size from a HEAD, asked all at once; 0 where unknown until its download says.
  private static func sizes(_ items: [DownloadItem]) -> [UInt64] {
    let transport = StoreTransport()
    let found = UnsafeMutableBufferPointer<UInt64>.allocate(capacity: items.count)
    defer { found.deallocate() }
    nonisolated(unsafe) let into = found
    DispatchQueue.concurrentPerform(iterations: items.count) { index in
      into[index] = transport.size(url: items[index].url) ?? 0
    }
    return Array(found)
  }

  private static func file(of task: URLSessionTask) -> DownloadTask? {
    task.taskDescription.flatMap {
      try? JSONDecoder().decode(DownloadTask.self, from: Data($0.utf8))
    }
  }

  // The job is over: says whether the region is whole, and lets a waiting unit map in.
  private func finish(_ region: String) {
    let missing = (try? store.downloadList(region: region, nowMs: Self.now()).count) ?? -1
    if missing == 0 {
      let bytes = store.downloads().first { $0.region == region }?.bytes ?? 0
      OfflineStore.log("download \(region) complete \(bytes)")
      let status = store.adoptPending()
      if status.sweptFiles > 0 {
        OfflineStore.log("swept \(status.sweptFiles) files \(status.sweptBytes)")
      }
    } else {
      OfflineStore.log("download \(region) incomplete: \(missing) files missing")
    }
    publish(finished: true)
  }

  func urlSession(
    _ session: URLSession, downloadTask: URLSessionDownloadTask, didWriteData bytesWritten: Int64,
    totalBytesWritten: Int64, totalBytesExpectedToWrite: Int64
  ) {
    guard let file = Self.file(of: downloadTask) else { return }
    lock.withLock {
      guard jobs[file.region]?.id == file.job else { return }
      jobs[file.region]?.received[downloadTask.taskIdentifier] = UInt64(totalBytesWritten)
      if totalBytesExpectedToWrite > 0 {
        jobs[file.region]?.expected[downloadTask.taskIdentifier] = UInt64(
          totalBytesExpectedToWrite)
      }
    }
    publish(finished: false)
  }

  func urlSession(
    _ session: URLSession, downloadTask: URLSessionDownloadTask,
    didFinishDownloadingTo location: URL
  ) {
    guard let file = Self.file(of: downloadTask) else { return }
    let status = (downloadTask.response as? HTTPURLResponse)?.statusCode ?? 0
    guard status == 200 else {
      OfflineStore.log("download \(file.path) answered \(status)")
      return
    }
    // Under `pinLock`, so a region removed meanwhile is not pinned again by its last file.
    pinLock.withLock {
      let live = lock.withLock {
        jobs[file.region].map { $0.id == file.job }
          ?? (!reconnected && !forgotten.contains(file.region))
      }
      guard live else { return }
      do {
        // The system deletes `location` when this returns, so the store takes it now.
        try store.adopt(region: file.region, item: file.item, file: location.path)
      } catch {
        OfflineStore.log("download \(file.path) not kept: \(error)")
      }
    }
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
    guard let file = Self.file(of: task) else { return }
    if let error, (error as? URLError)?.code != .cancelled {
      OfflineStore.log("download \(file.path) failed: \(error.localizedDescription)")
    }
    // Every event comes on one serial queue, so the last task out ends the job. Until the tasks
    // a previous launch left are known, a task of its job keeps the job, which reconnect() ends.
    let ended = lock.withLock { () -> Bool in
      if !reconnected, jobs[file.region] == nil, !forgotten.contains(file.region) {
        jobs[file.region] = Job(id: file.job, update: file.update, wifiOnly: file.wifiOnly)
      }
      if var job = jobs[file.region], job.id == file.job {
        job.received[task.taskIdentifier] = job.expected[task.taskIdentifier]
        job.open.remove(task.taskIdentifier)
        let ended = reconnected && job.open.isEmpty
        jobs[file.region] = ended ? nil : job
        return ended
      } else {
        return false
      }
    }
    if ended {
      finish(file.region)
    } else {
      publish(finished: false)
    }
  }

  func urlSessionDidFinishEvents(forBackgroundURLSession session: URLSession) {
    let completion = lock.withLock { () -> (@Sendable () -> Void)? in
      let completion = backgroundCompletion
      backgroundCompletion = nil
      eventsDelivered = completion == nil
      return completion
    }
    if let completion { DispatchQueue.main.async { completion() } }
  }
}
