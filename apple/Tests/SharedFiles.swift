import Foundation

/// Finds this bundle, whichever machine the tests run on.
private final class BundleAnchor {}

/// A file or folder of the repository's `shared/`, by its name in the test bundle: Xcode Cloud runs
/// the tests on a machine without the repository. Stops the run where it is missing.
func sharedFile(_ name: String) -> URL {
  let file = Bundle(for: BundleAnchor.self).resourceURL!.appending(path: name)
  precondition(
    FileManager.default.fileExists(atPath: file.path),
    "\(name) is not in the test bundle: list it under ScenicTests in apple/project.yml")
  return file
}
