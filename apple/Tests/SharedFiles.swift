import Foundation

/// Finds this bundle, whichever machine the tests run on.
private final class BundleAnchor {}

/// A file or folder of the repository's `shared/`, by its name in the test bundle. Stops the run
/// where it is missing.
func sharedFile(_ name: String) -> URL {
  let file = Bundle(for: BundleAnchor.self).resourceURL!.appending(path: name)
  precondition(
    FileManager.default.fileExists(atPath: file.path),
    "\(name) is not in the test bundle: list it under ScenicTests in apple/project.yml")
  return file
}

/// Waits until `condition` holds, for at least thirty seconds before giving up, so a slow machine
/// has time to get there.
@MainActor func eventually(_ condition: () -> Bool) async {
  for _ in 0..<3000 where !condition() {
    try? await Task.sleep(for: .milliseconds(10))
  }
}
