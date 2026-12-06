// FloorBurstApp.swift — macOS & visionOS Multiplatform App Entry Point
// Memory: mem_1ChjK5XawJnDTwUYUY7sL2, mem_1Chjegd5HWXea5vRG2XbaW, mem_1Chm3iF2iSpTkDCF1KBjW3

import SwiftUI

#if os(macOS)
import AppKit

final class MacAppLifecycleDelegate: NSObject, NSApplicationDelegate {
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool {
        true
    }
}
#endif

@main
struct FloorBurstApp: App {
    #if os(macOS)
    @NSApplicationDelegateAdaptor(MacAppLifecycleDelegate.self) private var appDelegate
    #endif

    @StateObject private var engine = FloorBurstEngine()

    var body: some Scene {
        WindowGroup {
            ContentView(engine: engine)
                .onOpenURL { url in
                    engine.handleDeepLink(url)
                }
        }
        #if os(macOS)
        .defaultSize(width: 1180, height: 760)
        .commands {
            CommandMenu("Language") {
                ForEach(AppLanguage.allCases) { lang in
                    Button {
                        engine.localization.language = lang
                    } label: {
                        Text(engine.localization.language == lang ? "✓ \(lang.displayName)" : lang.displayName)
                    }
                }
            }
        }
        #else
        .defaultSize(width: 1280, height: 820)
        #endif

        #if os(visionOS)
        ImmersiveSpace(id: "club-immersive") {
            SpatialClubImmersiveView(engine: engine)
        }
        .immersionStyle(selection: .constant(.mixed), in: .mixed, .full)
        #endif
    }
}
