// swift-tools-version: 6.2
import PackageDescription

// Everything below the UI. The Rust core comes in as ScenicFFI.xcframework, and its Swift
// bindings are generated into Sources/AppCore/Generated; `scripts/build-xcframework.sh` builds both.
let package = Package(
  name: "AppCore",
  platforms: [.iOS(.v26)],
  products: [
    .library(name: "AppCore", targets: ["AppCore"])
  ],
  targets: [
    .binaryTarget(name: "ScenicFFI", path: "ScenicFFI.xcframework"),
    .target(name: "AppCore", dependencies: ["ScenicFFI"]),
  ]
)
