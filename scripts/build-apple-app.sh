#!/usr/bin/env bash
# build-apple-app.sh — FloorBurst (macOS & visionOS) ビルド・App Sandbox バンドル検証・TestFlight Archive スクリプト
#
# Team: ANYCREATIVE, K.K. (3EQKG4B352)
# Bundle ID (Universal App 1枠同居):
#   - macOS & visionOS: tech.anycreative.floorburst
#
# 使い方:
#   ./scripts/build-apple-app.sh                  # macOS Release + XCTest + visionOS Simulator Release ビルド & バンドル/Sandbox 検証
#   ./scripts/build-apple-app.sh --reinstall      # macOS FloorBurst.app をビルドして ~/Applications/FloorBurst.app に配置
#   ./scripts/build-apple-app.sh --archive-macos  # Mac App Store / TestFlight 用 .xcarchive (＋証明書があれば .pkg) を ./dist に生成
#   ./scripts/build-apple-app.sh --archive-visionos # visionOS App Store / TestFlight 用 .xcarchive を ./dist に生成
set -euo pipefail

export PATH="$HOME/.local/share/mise/shims:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH"

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
APPLE_DIR="$REPO_ROOT/apps/apple"
DIST_DIR="$REPO_ROOT/dist"
DERIVED_DIR="$APPLE_DIR/build"

MODE="all"
for arg in "$@"; do
    case "$arg" in
        --verify) MODE="verify-only" ;;
        --reinstall) MODE="reinstall" ;;
        --archive-macos) MODE="archive-macos" ;;
        --archive-visionos) MODE="archive-visionos" ;;
        *)
            echo "Unknown option: $arg" >&2
            echo "Usage: $0 [--verify | --reinstall | --archive-macos | --archive-visionos]" >&2
            exit 2
            ;;
    esac
done

CARGO_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$REPO_ROOT/Cargo.toml" | head -1)"
PROJECT_VERSION="$(sed -n 's/^[[:space:]]*MARKETING_VERSION:[[:space:]]*"\(.*\)"/\1/p' "$APPLE_DIR/project.yml" | head -1)"
if [ -z "$CARGO_VERSION" ]; then
    echo "Failed to read version from Cargo.toml" >&2
    exit 1
fi
if [ "$CARGO_VERSION" != "$PROJECT_VERSION" ]; then
    echo "Version mismatch: Cargo.toml ($CARGO_VERSION) != apps/apple/project.yml ($PROJECT_VERSION)" >&2
    exit 1
fi
BUILD_NUMBER="$(git -C "$REPO_ROOT" rev-list --count HEAD)"

verify_macos_bundle() {
    local app_path="$1"
    local plist="$app_path/Contents/Info.plist"
    echo "==> Verifying macOS bundle: $app_path"
    test -f "$app_path/Contents/MacOS/FloorBurst"
    test -f "$app_path/Contents/Resources/clubs/underground-floor.kdl"
    test -f "$app_path/Contents/Resources/clubs/live-arena.kdl"
    test -f "$app_path/Contents/Resources/assets/dj_monolith.obj"
    test -f "$app_path/Contents/Resources/shaders/holo_core.metal"

    local bundle_id
    bundle_id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")"
    if [ "$bundle_id" != "tech.anycreative.floorburst" ]; then
        echo "Expected macOS Bundle ID tech.anycreative.floorburst, got $bundle_id" >&2
        exit 1
    fi
    local exempt
    exempt="$(/usr/libexec/PlistBuddy -c 'Print :ITSAppUsesNonExemptEncryption' "$plist")"
    if [ "$exempt" != "false" ]; then
        echo "Expected ITSAppUsesNonExemptEncryption=false, got $exempt" >&2
        exit 1
    fi
    local scheme
    scheme="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleURLTypes:0:CFBundleURLSchemes:0' "$plist")"
    if [ "$scheme" != "floorburst" ]; then
        echo "Expected URL scheme floorburst, got $scheme" >&2
        exit 1
    fi
    local local_net_desc
    local_net_desc="$(/usr/libexec/PlistBuddy -c 'Print :NSLocalNetworkUsageDescription' "$plist")"
    if [ -z "$local_net_desc" ]; then
        echo "Expected non-empty NSLocalNetworkUsageDescription in macOS Info.plist" >&2
        exit 1
    fi
    for loc_idx in 0 1 2; do
        /usr/libexec/PlistBuddy -c "Print :CFBundleLocalizations:${loc_idx}" "$plist" >/dev/null
    done

    # Verify App Sandbox entitlements embedded in binary signature (and absence of Sparkle)
    if [ -d "$app_path/Contents/Frameworks/Sparkle.framework" ]; then
        echo "Sparkle.framework must NOT be present in MAS/App Store bundle" >&2
        exit 1
    fi
    local ent_xml
    ent_xml="$(codesign -d --entitlements :- "$app_path" 2>/dev/null)"
    echo "$ent_xml" | grep -q "com.apple.security.app-sandbox"
    echo "$ent_xml" | grep -q "com.apple.security.network.client"
    echo "$ent_xml" | grep -q "com.apple.security.files.user-selected.read-only"
    if echo "$ent_xml" | grep -q "disable-library-validation"; then
        echo "disable-library-validation is forbidden for Mac App Store" >&2
        exit 1
    fi
    echo "    ✓ macOS bundle & App Sandbox entitlements verified ($bundle_id)"
}

verify_visionos_bundle() {
    local app_path="$1"
    local plist="$app_path/Info.plist"
    echo "==> Verifying visionOS bundle: $app_path"
    test -f "$app_path/FloorBurst"
    test -f "$app_path/clubs/underground-floor.kdl"
    test -f "$app_path/clubs/live-arena.kdl"
    test -f "$app_path/assets/dj_monolith.obj"
    test -f "$app_path/shaders/holo_core.metal"

    local bundle_id
    bundle_id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$plist")"
    if [ "$bundle_id" != "tech.anycreative.floorburst" ]; then
        echo "Expected visionOS Bundle ID tech.anycreative.floorburst, got $bundle_id" >&2
        exit 1
    fi
    local exempt
    exempt="$(/usr/libexec/PlistBuddy -c 'Print :ITSAppUsesNonExemptEncryption' "$plist")"
    if [ "$exempt" != "false" ]; then
        echo "Expected visionOS ITSAppUsesNonExemptEncryption=false, got $exempt" >&2
        exit 1
    fi
    local scheme
    scheme="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleURLTypes:0:CFBundleURLSchemes:0' "$plist")"
    if [ "$scheme" != "floorburst" ]; then
        echo "Expected visionOS URL scheme floorburst, got $scheme" >&2
        exit 1
    fi
    local local_net_desc
    local_net_desc="$(/usr/libexec/PlistBuddy -c 'Print :NSLocalNetworkUsageDescription' "$plist")"
    if [ -z "$local_net_desc" ]; then
        echo "Expected non-empty NSLocalNetworkUsageDescription in visionOS Info.plist" >&2
        exit 1
    fi
    for loc_idx in 0 1 2; do
        /usr/libexec/PlistBuddy -c "Print :CFBundleLocalizations:${loc_idx}" "$plist" >/dev/null
    done
    if grep -q "com.apple.security.app-sandbox" "$APPLE_DIR/FloorBurst/FloorBurstVision.entitlements"; then
        echo "macOS-only com.apple.security.app-sandbox must NOT be in FloorBurstVision.entitlements" >&2
        exit 1
    fi
    echo "    ✓ visionOS bundle verified ($bundle_id)"
}

if [ "$MODE" = "verify-only" ]; then
    if [ ! -d "$DIST_DIR/FloorBurst.app" ]; then
        echo "No built bundle at $DIST_DIR/FloorBurst.app — run ./scripts/build-apple-app.sh first" >&2
        exit 1
    fi
    verify_macos_bundle "$DIST_DIR/FloorBurst.app"
    if [ -d "$DERIVED_DIR/Build/Products/Release-xrsimulator/FloorBurst.app" ]; then
        verify_visionos_bundle "$DERIVED_DIR/Build/Products/Release-xrsimulator/FloorBurst.app"
    fi
    exit 0
fi

echo "==> [1/4] Generating macOS & visionOS AppIcon catalogs"
swift "$APPLE_DIR/scripts/make-appicons.swift"

echo "==> [2/4] Generating FloorBurst.xcodeproj via xcodegen (v${CARGO_VERSION}, build ${BUILD_NUMBER})"
(cd "$APPLE_DIR" && xcodegen generate)

if [ "$MODE" = "archive-macos" ]; then
    mkdir -p "$DIST_DIR"
    ARCHIVE_PATH="$DIST_DIR/FloorBurst-macOS.xcarchive"
    EXPORT_DIR="$DIST_DIR/export-macos"
    EXPORT_PLIST="$DIST_DIR/ExportOptions-macOS.plist"
    rm -rf "$ARCHIVE_PATH" "$EXPORT_DIR"
    echo "==> [3/4] Archiving FloorBurst (macOS) for App Store / TestFlight -> $ARCHIVE_PATH"
    if grep -ql "FloorBurst Mac App Store" "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"/* 2>/dev/null; then
        xcodebuild -project "$APPLE_DIR/FloorBurst.xcodeproj" \
            -scheme FloorBurst \
            -configuration Release \
            -destination "generic/platform=macOS" \
            -archivePath "$ARCHIVE_PATH" \
            MARKETING_VERSION="$CARGO_VERSION" \
            CURRENT_PROJECT_VERSION="$BUILD_NUMBER" \
            CODE_SIGN_STYLE=Manual \
            CODE_SIGN_IDENTITY="Apple Distribution: ANYCREATIVE, K.K. (3EQKG4B352)" \
            PROVISIONING_PROFILE_SPECIFIER="FloorBurst Mac App Store" \
            archive
        cat > "$EXPORT_PLIST" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>method</key>
    <string>app-store-connect</string>
    <key>teamID</key>
    <string>3EQKG4B352</string>
    <key>signingStyle</key>
    <string>manual</string>
    <key>signingCertificate</key>
    <string>Apple Distribution</string>
    <key>installerSigningCertificate</key>
    <string>3rd Party Mac Developer Installer</string>
    <key>provisioningProfiles</key>
    <dict>
        <key>tech.anycreative.floorburst</key>
        <string>FloorBurst Mac App Store</string>
    </dict>
</dict>
</plist>
PLIST
        xcodebuild -exportArchive \
            -archivePath "$ARCHIVE_PATH" \
            -exportOptionsPlist "$EXPORT_PLIST" \
            -exportPath "$EXPORT_DIR"
        PKG_PATH="$DIST_DIR/FloorBurst-${CARGO_VERSION}-macos.pkg"
        cp "$EXPORT_DIR/FloorBurst.pkg" "$PKG_PATH"
        verify_macos_bundle "$ARCHIVE_PATH/Products/Applications/FloorBurst.app"
        pkgutil --check-signature "$PKG_PATH"
        echo "✅ Created signed MAS TestFlight installer: $PKG_PATH"
    else
        xcodebuild -project "$APPLE_DIR/FloorBurst.xcodeproj" \
            -scheme FloorBurst \
            -configuration Release \
            -destination "generic/platform=macOS" \
            -archivePath "$ARCHIVE_PATH" \
            MARKETING_VERSION="$CARGO_VERSION" \
            CURRENT_PROJECT_VERSION="$BUILD_NUMBER" \
            -allowProvisioningUpdates \
            archive
        verify_macos_bundle "$ARCHIVE_PATH/Products/Applications/FloorBurst.app"
        echo "✅ Created macOS Archive: $ARCHIVE_PATH (open in Xcode Organizer to Distribute to TestFlight / App Store Connect)"
    fi
    exit 0
fi

if [ "$MODE" = "archive-visionos" ]; then
    mkdir -p "$DIST_DIR"
    ARCHIVE_PATH="$DIST_DIR/FloorBurst-visionOS.xcarchive"
    EXPORT_DIR="$DIST_DIR/export-visionos"
    EXPORT_PLIST="$DIST_DIR/ExportOptions-visionOS.plist"
    rm -rf "$ARCHIVE_PATH" "$EXPORT_DIR"
    echo "==> [3/4] Archiving FloorBurstVision (visionOS) for App Store / TestFlight -> $ARCHIVE_PATH"
    if grep -ql "FloorBurst iOS App Store" "$HOME/Library/Developer/Xcode/UserData/Provisioning Profiles"/* 2>/dev/null; then
        xcodebuild -project "$APPLE_DIR/FloorBurst.xcodeproj" \
            -scheme FloorBurstVision \
            -configuration Release \
            -destination "generic/platform=visionOS" \
            -archivePath "$ARCHIVE_PATH" \
            MARKETING_VERSION="$CARGO_VERSION" \
            CURRENT_PROJECT_VERSION="$BUILD_NUMBER" \
            CODE_SIGN_STYLE=Manual \
            CODE_SIGN_IDENTITY="Apple Distribution: ANYCREATIVE, K.K. (3EQKG4B352)" \
            PROVISIONING_PROFILE_SPECIFIER="FloorBurst iOS App Store" \
            archive
        verify_visionos_bundle "$ARCHIVE_PATH/Products/Applications/FloorBurst.app"
        cat > "$EXPORT_PLIST" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>method</key>
    <string>app-store-connect</string>
    <key>teamID</key>
    <string>3EQKG4B352</string>
    <key>signingStyle</key>
    <string>manual</string>
    <key>signingCertificate</key>
    <string>Apple Distribution</string>
    <key>provisioningProfiles</key>
    <dict>
        <key>tech.anycreative.floorburst</key>
        <string>FloorBurst iOS App Store</string>
    </dict>
</dict>
</plist>
PLIST
        xcodebuild -exportArchive \
            -archivePath "$ARCHIVE_PATH" \
            -exportOptionsPlist "$EXPORT_PLIST" \
            -exportPath "$EXPORT_DIR"
        IPA_PATH="$DIST_DIR/FloorBurst-${CARGO_VERSION}-visionos.ipa"
        cp "$EXPORT_DIR/FloorBurst.ipa" "$IPA_PATH"
        echo "✅ Created signed visionOS TestFlight package: $IPA_PATH"
    else
        xcodebuild -project "$APPLE_DIR/FloorBurst.xcodeproj" \
            -scheme FloorBurstVision \
            -configuration Release \
            -destination "generic/platform=visionOS" \
            -archivePath "$ARCHIVE_PATH" \
            MARKETING_VERSION="$CARGO_VERSION" \
            CURRENT_PROJECT_VERSION="$BUILD_NUMBER" \
            -allowProvisioningUpdates \
            archive
        verify_visionos_bundle "$ARCHIVE_PATH/Products/Applications/FloorBurst.app"
        echo "✅ Created visionOS Archive: $ARCHIVE_PATH (open in Xcode Organizer to Distribute to TestFlight / App Store Connect)"
    fi
    exit 0
fi

echo "==> [3/4] Building macOS FloorBurst.app (Release) & running XCTest suite"
xcodebuild -project "$APPLE_DIR/FloorBurst.xcodeproj" \
    -scheme FloorBurst \
    -configuration Release \
    -destination "platform=macOS,arch=arm64" \
    -derivedDataPath "$DERIVED_DIR" \
    MARKETING_VERSION="$CARGO_VERSION" \
    CURRENT_PROJECT_VERSION="$BUILD_NUMBER" \
    CODE_SIGN_IDENTITY="-" \
    CODE_SIGNING_REQUIRED=NO \
    CODE_SIGNING_ALLOWED=NO \
    build

MAC_APP="$DERIVED_DIR/Build/Products/Release/FloorBurst.app"
codesign --force --deep --sign - --entitlements "$APPLE_DIR/FloorBurst/FloorBurst.entitlements" "$MAC_APP"
verify_macos_bundle "$MAC_APP"

mkdir -p "$DIST_DIR"
rm -rf "$DIST_DIR/FloorBurst.app"
cp -R "$MAC_APP" "$DIST_DIR/FloorBurst.app"

if [ "$MODE" = "reinstall" ]; then
    mkdir -p "$HOME/Applications"
    rm -rf "$HOME/Applications/FloorBurst.app"
    cp -R "$MAC_APP" "$HOME/Applications/FloorBurst.app"
    echo "✅ Installed $HOME/Applications/FloorBurst.app"
    exit 0
fi

xcodebuild -project "$APPLE_DIR/FloorBurst.xcodeproj" \
    -scheme FloorBurstMacTests \
    -configuration Debug \
    -destination "platform=macOS,arch=arm64" \
    -derivedDataPath "$DERIVED_DIR" \
    CODE_SIGN_IDENTITY="-" \
    CODE_SIGNING_REQUIRED=NO \
    CODE_SIGNING_ALLOWED=NO \
    test

echo "==> [4/4] Building visionOS FloorBurst.app (visionOS Simulator Release)"
xcodebuild -project "$APPLE_DIR/FloorBurst.xcodeproj" \
    -scheme FloorBurstVision \
    -configuration Release \
    -destination "generic/platform=visionOS Simulator" \
    -derivedDataPath "$DERIVED_DIR" \
    MARKETING_VERSION="$CARGO_VERSION" \
    CURRENT_PROJECT_VERSION="$BUILD_NUMBER" \
    CODE_SIGNING_ALLOWED=NO \
    build

VISION_SIM_APP="$DERIVED_DIR/Build/Products/Release-xrsimulator/FloorBurst.app"
verify_visionos_bundle "$VISION_SIM_APP"

echo "✅ FloorBurst Universal App (macOS & visionOS: tech.anycreative.floorburst) verified!"
