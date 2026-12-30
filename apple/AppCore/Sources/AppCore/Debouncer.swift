import Foundation

/// Runs the last action scheduled once `delay` passes with nothing newer scheduled, as the web's
/// search waits 300 ms after the last keystroke (`web/components/result-list.ts`).
@MainActor
public final class Debouncer {
  /// The search's wait after a keystroke.
  public static let searchDelay = Duration.milliseconds(300)

  private let delay: Duration
  private var pending: Task<Void, Never>?

  /// A debouncer that waits `delay`.
  public init(delay: Duration = searchDelay) {
    self.delay = delay
  }

  /// Replaces whatever was waiting with `action`.
  public func schedule(_ action: @escaping @MainActor () -> Void) {
    pending?.cancel()
    let delay = delay
    pending = Task { @MainActor in
      try? await Task.sleep(for: delay)
      guard !Task.isCancelled else { return }
      action()
    }
  }

  /// Drops whatever was waiting.
  public func cancel() {
    pending?.cancel()
    pending = nil
  }
}
