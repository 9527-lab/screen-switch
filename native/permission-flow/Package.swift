// swift-tools-version: 6.2
import PackageDescription

let package = Package(
    name: "ScreenSwitchPermissionFlow",
    platforms: [.macOS(.v14)],
    products: [.library(name: "ScreenSwitchPermissionFlow", type: .static, targets: ["ScreenSwitchPermissionFlow"])],
    dependencies: [
        // PermissionFlow v2.9.1 (MIT).
        .package(url: "https://github.com/jaywcjlove/PermissionFlow.git", revision: "a604773eab839cce894eaeeaf65f32d5368dc737")
    ],
    targets: [
        .target(name: "ScreenSwitchPermissionFlow", dependencies: [
            .product(name: "PermissionFlow", package: "PermissionFlow")
        ])
    ]
)
