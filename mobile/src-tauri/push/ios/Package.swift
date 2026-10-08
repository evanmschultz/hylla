// swift-tools-version:5.3

import PackageDescription

let package = Package(
  name: "hylla-push",
  platforms: [
    // The app's own deployment target (15.0, tauri.conf.json) is what ships; 5.3 manifests name
    // no newer floor.
    .iOS(.v13)
  ],
  products: [
    .library(
      name: "hylla-push",
      type: .static,
      targets: ["hylla-push"])
  ],
  dependencies: [
    // Copied here by Tauri's plugin build from the `tauri` crate this plugin is built against.
    .package(name: "Tauri", path: "../.tauri/tauri-api")
  ],
  targets: [
    .target(
      name: "hylla-push",
      dependencies: [
        .byName(name: "Tauri")
      ],
      path: "Sources")
  ]
)
