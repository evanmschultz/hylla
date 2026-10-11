// swift-tools-version:5.5

import PackageDescription

let package = Package(
  name: "tauri-plugin-hylla-markup",
  platforms: [
    .iOS(.v15)
  ],
  products: [
    .library(
      name: "tauri-plugin-hylla-markup",
      type: .static,
      targets: ["tauri-plugin-hylla-markup"])
  ],
  dependencies: [
    .package(name: "Tauri", path: "../.tauri/tauri-api")
  ],
  targets: [
    .target(
      name: "tauri-plugin-hylla-markup",
      dependencies: [
        .byName(name: "Tauri")
      ],
      path: "Sources")
  ]
)
