import AppCore
import Foundation

/// Plans trips off the main thread, one at a time and in the order asked, over one region's
/// router, opened on first need and kept until the region changes.
///
/// A newer ask cancels the plan running (`CityRouter.cancelPlans`), and an ask overtaken before
/// its turn never runs; both answer ``ScenicError/Cancelled``.
final class TripPlanner: @unchecked Sendable {
  private let store: Store
  private let overlays: Overlays
  private let queue = DispatchQueue(label: "cc.hafa.scenic.plans", qos: .userInitiated)
  private let lock = NSLock()
  // Guarded by `lock`.
  private var held: (region: String, router: CityRouter)?
  private var walks: Walks?
  private var latest = 0
  // The region entered last: a router that finishes opening for another is not kept, while one
  // for a region left and entered again before it finished is.
  private var wanted: String?
  private var opening: String?

  /// A planner reading the region's data through `store`, with the wind `overlays` holds.
  init(store: Store, overlays: Overlays) {
    self.store = store
    self.overlays = overlays
  }

  /// Plans `request` in `region` as ask `id`, overtaking every earlier ask. `opened` hears the
  /// region's factors when its router is ready, `streets` the graph's download, `preview` the
  /// first route; `done` the trip or the error. Every callback runs on the planner's queue.
  func plan(
    _ id: Int, _ request: TripRequest, in region: Region,
    opened: @escaping @Sendable ([String]) -> Void,
    streets: @escaping @Sendable (UInt64, UInt64?) -> Void,
    preview: @escaping @Sendable (PlanPreview) -> Void,
    done: @escaping @Sendable (Result<Trip, Error>) -> Void
  ) {
    lock.withLock {
      latest = id
      held?.router.cancelPlans()
    }
    queue.async { [self] in
      guard isLatest(id) else { return done(.failure(ScenicError.Cancelled)) }
      do {
        let router = try router(for: region, streets: streets)
        opened(router.factors())
        guard isLatest(id) else { return done(.failure(ScenicError.Cancelled)) }
        let trip = try router.planTrip(request: request, listener: PreviewHandler(preview))
        done(.success(trip))
      } catch {
        done(.failure(error))
      }
    }
  }

  /// Cancels every ask, as closing the trip does.
  func cancel() {
    lock.withLock {
      latest += 1
      held?.router.cancelPlans()
    }
  }

  /// Drops the route cache, as an endpoint drop does.
  func resetCache() {
    let router = lock.withLock { held?.router }
    queue.async { router?.resetCache() }
  }

  /// Weighs routes by `walks`, or (none) by no walks, in the router held and every one opened.
  func setWalks(_ walks: Walks?) {
    let router = lock.withLock {
      self.walks = walks
      return held?.router
    }
    queue.async { router?.setWalks(walks: walks) }
  }

  /// Makes `region` the one routed in: lets go of the router, so the region's can take its
  /// memory, and stops the download of another region's still opening, so the next plan starts
  /// at once.
  func enter(_ region: String) {
    let opening = lock.withLock {
      latest += 1
      wanted = region
      held?.router.cancelPlans()
      held = nil
      return self.opening
    }
    if let opening, opening != region { store.cancelDownloads(region: opening) }
  }

  private func isLatest(_ id: Int) -> Bool { lock.withLock { latest == id } }

  // Runs on the queue, so two opens never overlap.
  private func router(
    for region: Region, streets: @escaping @Sendable (UInt64, UInt64?) -> Void
  ) throws -> CityRouter {
    if let held = lock.withLock({ held }), held.region == region.id {
      return held.router
    } else {
      lock.withLock {
        held = nil
        opening = region.id
      }
      let opened = Result {
        try CityRouter.open(
          store: store, overlays: overlays, region: region.info,
          progress: StreetsProgress(streets))
      }
      // Stored and handed the walks under one lock, so a switch flipped meanwhile isn't lost.
      let kept = lock.withLock {
        opening = nil
        let kept = wanted == region.id
        if kept, case .success(let router) = opened {
          router.setWalks(walks: walks)
          held = (region.id, router)
        }
        return kept
      }
      if kept {
        return try opened.get()
      } else {
        throw ScenicError.Cancelled
      }
    }
  }
}

/// Hands a plan's first route to a closure.
private final class PreviewHandler: PlanListener, @unchecked Sendable {
  private let report: @Sendable (PlanPreview) -> Void

  init(_ report: @escaping @Sendable (PlanPreview) -> Void) {
    self.report = report
  }

  func preview(line: String, routeFeatures: Data, bounds: RegionBounds) {
    report(PlanPreview(line: line, features: routeFeatures, bounds: bounds))
  }
}

/// Hands the graph's download progress to a closure.
private final class StreetsProgress: ProgressListener, @unchecked Sendable {
  private let report: @Sendable (UInt64, UInt64?) -> Void

  init(_ report: @escaping @Sendable (UInt64, UInt64?) -> Void) {
    self.report = report
  }

  func progress(path: String, received: UInt64, total: UInt64?) {
    report(received, total)
  }
}
