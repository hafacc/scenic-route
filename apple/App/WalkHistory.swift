import AppCore
import CoreLocation
import Foundation

/// This device's walks, as the web's walk store and its Settings switch: whether the streets
/// walked are remembered, how many are, and the regions where some still read as familiar.
///
/// Fixes are queued with ``log(_:front:)`` and matched by ``settle(front:done:)``, one settle at
/// a time on a queue of its own. While the switch is off nothing is queued, and neither the
/// History layer nor the routes see the walks, which stay until ``forget()``.
///
/// The switch is kept as a file in the walks folder, which backups leave out, so a phone restored
/// from a backup starts with it off, as Android does.
@MainActor
@Observable
final class WalkHistory {
  /// Whether the streets walked are remembered.
  private(set) var remembering: Bool
  /// The streets remembered, in every region.
  private(set) var count = 0
  /// The fixes queued and not yet matched.
  private(set) var waiting = 0
  /// The region open on screen, the only one whose streets a settle may fetch.
  var shownRegion: String?
  /// Bumped two seconds after the streets last changed, refetching the History tiles, as the
  /// web's `SETTLE_MS`.
  private(set) var version = 0
  /// The regions where some street still reads as familiar.
  private(set) var familiarIn: Set<String> = []
  /// Whether the last Forget failed, so the walks are still there.
  var forgetFailed = false
  /// Called with the walks routes may weigh: the file while remembering, else none.
  @ObservationIgnored var onRouting: (Walks?) -> Void = { _ in } {
    didSet { onRouting(routed) }
  }

  @ObservationIgnored private let walks: Walks?
  @ObservationIgnored private let store: Store
  @ObservationIgnored private let overlays: Overlays
  @ObservationIgnored private let regions: [String]
  @ObservationIgnored private let switchFile: URL
  @ObservationIgnored private let queue = DispatchQueue(
    label: "cc.hafa.scenic.walks", qos: .utility)
  @ObservationIgnored private let gate = SettleGate()
  @ObservationIgnored private let tiles = Debouncer(delay: .seconds(2))
  @ObservationIgnored private var reads = 0

  /// The history kept in `walks` (none if its file would not open), matched over `store`'s
  /// graphs and drawn by `overlays`; the switch is on while `switchFile` exists.
  init(
    walks: Walks?, store: Store, overlays: Overlays, regions: Regions,
    switchFile: URL = WalkFile.folder().appending(path: "remembering")
  ) {
    self.walks = walks
    self.store = store
    self.overlays = overlays
    self.regions = regions.cities.map(\.id)
    self.switchFile = switchFile
    remembering = walks != nil && FileManager.default.fileExists(atPath: switchFile.path)
    overlays.setWalks(walks: routed)
    walks?.subscribe(
      listener: Listener { [weak self] in
        Task { @MainActor in self?.changed() }
      })
    read()
  }

  private var routed: Walks? { remembering ? walks : nil }

  /// Whether the walked-streets switch and the History layer are offered in `region`, as the
  /// web's `familiarHere`: the switch on and some street there still familiar.
  func offered(in region: String) -> Bool {
    remembering && familiarIn.contains(region)
  }

  /// Turns remembering on or off; the streets already remembered stay either way, and off drops
  /// the fixes still queued, since nothing will match them.
  func setRemembering(_ on: Bool) {
    guard on != remembering, walks != nil || !on else { return }
    remembering = on
    if on {
      try? FileManager.default.createDirectory(
        at: switchFile.deletingLastPathComponent(), withIntermediateDirectories: true)
      FileManager.default.createFile(atPath: switchFile.path, contents: nil)
    } else {
      try? FileManager.default.removeItem(at: switchFile)
    }
    overlays.setWalks(walks: routed)
    onRouting(routed)
    version += 1
    if on {
      settle(front: true)
    } else if let walks {
      queue.async {
        do {
          try walks.clearQueue()
        } catch {
          Self.log("clearing the queue failed: \(error)")
        }
      }
      queue.async { [weak self] in Task { @MainActor in self?.read() } }
    }
  }

  /// The app came to the front: drops old fixes and faded streets whatever the switch says, and
  /// matches what is queued while remembering.
  func cameToFront() {
    if let walks {
      queue.async { [weak self] in
        walks.prune(nowMs: Self.nowMs())
        Task { @MainActor in self?.read() }
      }
    }
    if remembering { settle(front: true) }
  }

  /// Queues fixes while remembering; `front` (the app in front) matches them at once, fetching
  /// the shown region's streets if they aren't on the phone yet.
  func log(_ locations: [CLLocation], front: Bool) {
    guard remembering, let walks else { return }
    let fixes = locations.compactMap(WalkFix.init)
    guard !fixes.isEmpty else { return }
    queue.async { walks.log(fixes: fixes) }
    if front { settle(front: true) }
  }

  /// Matches the queued fixes, after any already waiting; asks waiting together run as one.
  /// In `front`, the shown region's streets may be fetched; in the background none are. `done`
  /// runs once it has.
  func settle(front: Bool, done: @escaping @Sendable () -> Void = {}) {
    guard let walks else {
      done()
      return
    }
    if gate.request(shown: front ? shownRegion : nil) {
      let (store, overlays, gate) = (store, overlays, gate)
      queue.async { [weak self] in
        let settled = walks.settle(
          store: store, overlays: overlays, shown: gate.take(), nowMs: Self.nowMs())
        if settled.counted > 0 || settled.waiting > 0 {
          Self.log("settled: \(settled.counted) counted, \(settled.waiting) waiting")
        }
        // Forget stays enabled while fixes wait, even before any street is counted.
        let waiting = Int(settled.waiting)
        Task { @MainActor in self?.waiting = waiting }
      }
    }
    queue.async(execute: done)
  }

  /// Forgets every walk: streets, queued fixes and walks in progress.
  func forget() {
    guard let walks else { return }
    Task.detached(priority: .userInitiated) {
      let failed = (try? walks.forget()) == nil
      await MainActor.run { [weak self] in
        self?.forgetFailed = failed
        self?.read()
      }
    }
  }

  private func changed() {
    read()
    tiles.schedule { [weak self] in self?.version += 1 }
  }

  private func read() {
    guard let walks else { return }
    reads += 1
    let (read, regions) = (reads, regions)
    Task.detached(priority: .utility) {
      let now = Self.nowMs()
      let count = Int(walks.count())
      let waiting = Int(walks.waiting())
      let familiar = Set(regions.filter { walks.here(region: $0, nowMs: now) })
      await MainActor.run { [weak self] in
        guard let self, read == self.reads else { return }
        if count != self.count { Self.log("\(count) streets remembered") }
        self.count = count
        self.waiting = waiting
        self.familiarIn = familiar
      }
    }
  }

  private nonisolated static func nowMs() -> Int64 {
    Int64(Date.now.timeIntervalSince1970 * 1000)
  }

  /// Writes a line the device checks look for to the console and the unified log, in debug
  /// builds only, so a release phone's log never says when its owner walked.
  nonisolated static func log(_ line: String) {
    #if DEBUG
      NSLog("ScenicWalks: %@", line)
    #endif
  }
}

/// The settle waiting to start, so asks made while one waits join it.
private final class SettleGate: @unchecked Sendable {
  private let lock = NSLock()
  // The waiting settle's shown region, itself nil when none may fetch; nil when none waits.
  private var waiting: String??

  /// Records an ask, `shown` the region whose streets it may fetch; true when none was waiting,
  /// so one must be queued.
  func request(shown: String?) -> Bool {
    lock.withLock {
      if let waiting {
        let merged: String? = shown ?? waiting
        self.waiting = .some(merged)
        return false
      } else {
        waiting = .some(shown)
        return true
      }
    }
  }

  /// Starts the waiting settle: the region whose streets it may fetch.
  func take() -> String? {
    lock.withLock {
      defer { waiting = nil }
      return waiting ?? nil
    }
  }
}

/// Hands the walks' change notices to a closure.
private final class Listener: WalksListener, @unchecked Sendable {
  private let heard: @Sendable () -> Void

  init(_ heard: @escaping @Sendable () -> Void) {
    self.heard = heard
  }

  func changed() { heard() }
}
