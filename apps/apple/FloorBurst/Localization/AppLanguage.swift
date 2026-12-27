// AppLanguage.swift — 3-Language Live Switching Foundation (English [Default] / 日本語 / Deutsch)
// Memory: mem_1Chm3Yf63HhnxExdLMEeRK, mem_1Chm3iF2iSpTkDCF1KBjW3

import Combine
import Foundation

public enum AppLanguage: String, CaseIterable, Identifiable, Sendable {
    case en = "en"
    case ja = "ja"
    case de = "de"

    public var id: String { rawValue }

    public var displayName: String {
        switch self {
        case .en: "English"
        case .ja: "日本語"
        case .de: "Deutsch"
        }
    }

    public var shortCode: String {
        switch self {
        case .en: "EN"
        case .ja: "JA"
        case .de: "DE"
        }
    }
}

public enum L10nKey: CaseIterable, Sendable {
    case tagline
    case instantShowcaseHeader
    case instantShowcaseSubtitle
    case presetAutoSwapTitle
    case presetAutoSwapSubtitle
    case presetUndergroundTitle
    case presetUndergroundSubtitle
    case presetArenaTitle
    case presetArenaSubtitle
    case startBuiltInDemo
    case followSelfDemo
    case liveServerHeader
    case serverPlaceholder
    case guestNamePlaceholder
    case fieldAddressPlaceholder
    case joinTokenPlaceholder
    case destinationLocalField
    case recentServersLabel
    case fallbackKdlDefault
    case resetAction
    case diveInAction
    case connectingStatus
    case disconnectAction
    case controlsHint
    case syncingField
    case followCameraButton
    case muteAudioLabel
    case unmuteAudioLabel
    case spatialClubEnter
    case spatialClubExit
    case diveMenuButton
    case languageMenuLabel
    case emptyServerError
    case roomHashFieldError
    case invalidFieldAddressError
    case demoStartError
    case kdlReadErrorPrefix
}

@MainActor
public final class LocalizationStore: ObservableObject {
    public static let storageKey = "floorburst.appLanguage"

    @Published public var language: AppLanguage {
        didSet {
            defaults.set(language.rawValue, forKey: Self.storageKey)
        }
    }

    private let defaults: UserDefaults

    public init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
        if let saved = defaults.string(forKey: Self.storageKey),
           let parsed = AppLanguage(rawValue: saved)
        {
            self.language = parsed
        } else {
            // Ladyland & 4-brothers contract: initial default is strictly English (.en)
            self.language = .en
        }
    }

    public func t(_ key: L10nKey) -> String {
        Self.translate(key, language: language)
    }

    public nonisolated static func translate(_ key: L10nKey, language: AppLanguage) -> String {
        switch (language, key) {
        // Brand tagline stays iconic, with localized subtitles explaining the experience
        case (_, .tagline):
            return "Make your club. Perform. Dive in together."

        // Instant Showcase / Guideline 4.2 Offline Demo
        case (.en, .instantShowcaseHeader):
            return "Instant Club Demo (No Server Required)"
        case (.ja, .instantShowcaseHeader):
            return "内蔵クラブデモ（サーバー不要・ワンクリック体験）"
        case (.de, .instantShowcaseHeader):
            return "Integrierte Club-Demo (Kein Server erforderlich)"

        case (.en, .instantShowcaseSubtitle):
            return "Jump straight into synchronized 24-bit/48kHz synth audio, reactive lighting, and 3D floor presence."
        case (.ja, .instantShowcaseSubtitle):
            return "外部サーバーやターミナル操作なしで、24-bit/48kHz 同期サウンドと 3D 空間演出をすぐ体験できます。"
        case (.de, .instantShowcaseSubtitle):
            return "Erlebe sofort synchronisiertes 24-Bit/48-kHz-Audio, reaktive Lichtkunst und 3D-Club-Präsenz."

        case (.en, .presetAutoSwapTitle):
            return "Auto-Swap Set"
        case (.ja, .presetAutoSwapTitle):
            return "自動スワップ演出"
        case (.de, .presetAutoSwapTitle):
            return "Auto-Wechsel-Set"

        case (.en, .presetAutoSwapSubtitle):
            return "Underground ⇄ Arena"
        case (.ja, .presetAutoSwapSubtitle):
            return "Underground ⇄ Arena"
        case (.de, .presetAutoSwapSubtitle):
            return "Underground ⇄ Arena"

        case (.en, .presetUndergroundTitle):
            return "Underground"
        case (.ja, .presetUndergroundTitle):
            return "Underground"
        case (.de, .presetUndergroundTitle):
            return "Underground"

        case (.en, .presetUndergroundSubtitle):
            return "Deep Holo Basement"
        case (.ja, .presetUndergroundSubtitle):
            return "地下フロア・モノリス"
        case (.de, .presetUndergroundSubtitle):
            return "Tiefer Holo-Club"

        case (.en, .presetArenaTitle):
            return "Starlight Arena"
        case (.ja, .presetArenaTitle):
            return "Starlight Arena"
        case (.de, .presetArenaTitle):
            return "Starlight Arena"

        case (.en, .presetArenaSubtitle):
            return "Wide Dome Stage"
        case (.ja, .presetArenaSubtitle):
            return "大型ドームステージ"
        case (.de, .presetArenaSubtitle):
            return "Große Kuppelbühne"

        case (.en, .startBuiltInDemo):
            return "Dive into Built-in Club"
        case (.ja, .startBuiltInDemo):
            return "内蔵クラブに飛び込む"
        case (.de, .startBuiltInDemo):
            return "In Club-Demo eintauchen"

        case (.en, .followSelfDemo):
            return "Follow-Self View"
        case (.ja, .followSelfDemo):
            return "自分追従カメラで開始"
        case (.de, .followSelfDemo):
            return "Verfolgerkamera"

        // Live Server Connection
        case (.en, .liveServerHeader):
            return "Connect to a Live Field Server (24-bit / 48kHz QUIC)"
        case (.ja, .liveServerHeader):
            return "ライブ Field サーバーへ接続（24-bit / 48kHz QUIC）"
        case (.de, .liveServerHeader):
            return "Mit Live-Field-Server verbinden (24-Bit / 48 kHz QUIC)"

        case (.en, .serverPlaceholder):
            return "Server (e.g. 127.0.0.1:7880)"
        case (.ja, .serverPlaceholder):
            return "接続先アドレス (例: 127.0.0.1:7880)"
        case (.de, .serverPlaceholder):
            return "Serveradresse (z. B. 127.0.0.1:7880)"

        case (.en, .guestNamePlaceholder):
            return "Guest Name (optional)"
        case (.ja, .guestNamePlaceholder):
            return "表示名（任意）"
        case (.de, .guestNamePlaceholder):
            return "Gastname (optional)"

        case (.en, .fieldAddressPlaceholder):
            return "Field (~hq or @owner~slug, optional)"
        case (.ja, .fieldAddressPlaceholder):
            return "会場アドレス (~hq / @owner~slug、任意)"
        case (.de, .fieldAddressPlaceholder):
            return "Field (~hq oder @owner~slug, optional)"

        case (.en, .joinTokenPlaceholder):
            return "Hub join_token (optional)"
        case (.ja, .joinTokenPlaceholder):
            return "入場トークン join_token（任意）"
        case (.de, .joinTokenPlaceholder):
            return "Hub join_token (optional)"

        case (.en, .destinationLocalField):
            return "Local Mac Field (127.0.0.1:7880)"
        case (.ja, .destinationLocalField):
            return "この Mac の Field (127.0.0.1:7880)"
        case (.de, .destinationLocalField):
            return "Lokales Mac-Field (127.0.0.1:7880)"

        case (.en, .recentServersLabel):
            return "Saved:"
        case (.ja, .recentServersLabel):
            return "履歴:"
        case (.de, .recentServersLabel):
            return "Verlauf:"

        case (.en, .fallbackKdlDefault):
            return "Fallback KDL (Default)"
        case (.ja, .fallbackKdlDefault):
            return "フォールバック KDL（既定）"
        case (.de, .fallbackKdlDefault):
            return "Fallback-KDL (Standard)"

        case (.en, .resetAction):
            return "Reset"
        case (.ja, .resetAction):
            return "リセット"
        case (.de, .resetAction):
            return "Zurücksetzen"

        case (.en, .diveInAction):
            return "Dive In"
        case (.ja, .diveInAction):
            return "接続してダイブ"
        case (.de, .diveInAction):
            return "Verbinden"

        case (.en, .connectingStatus):
            return "Connecting…"
        case (.ja, .connectingStatus):
            return "接続中…"
        case (.de, .connectingStatus):
            return "Verbinde…"

        case (.en, .disconnectAction):
            return "Leave Club"
        case (.ja, .disconnectAction):
            return "退室する"
        case (.de, .disconnectAction):
            return "Club verlassen"

        case (.en, .controlsHint):
            return "Move: WASD / Arrows / Pad · Camera: C"
        case (.ja, .controlsHint):
            return "移動: WASD / 矢印 / パッド · 視点切替: C"
        case (.de, .controlsHint):
            return "Bewegen: WASD / Pfeile / Pad · Kamera: C"

        // HUD & Menus
        case (.en, .syncingField):
            return "Syncing Field…"
        case (.ja, .syncingField):
            return "空間同期中…"
        case (.de, .syncingField):
            return "Synchronisiere…"

        case (.en, .followCameraButton):
            return "Follow [C]"
        case (.ja, .followCameraButton):
            return "追従 [C]"
        case (.de, .followCameraButton):
            return "Folgen [C]"

        case (.en, .muteAudioLabel):
            return "Mute Audio"
        case (.ja, .muteAudioLabel):
            return "ミュート"
        case (.de, .muteAudioLabel):
            return "Ton aus"

        case (.en, .unmuteAudioLabel):
            return "Unmute Audio"
        case (.ja, .unmuteAudioLabel):
            return "ミュート解除"
        case (.de, .unmuteAudioLabel):
            return "Ton an"

        case (.en, .spatialClubEnter):
            return "Spatial Club"
        case (.ja, .spatialClubEnter):
            return "空間モード"
        case (.de, .spatialClubEnter):
            return "Spatial-Club"

        case (.en, .spatialClubExit):
            return "Exit Spatial"
        case (.ja, .spatialClubExit):
            return "空間を閉じる"
        case (.de, .spatialClubExit):
            return "Spatial beenden"

        case (.en, .diveMenuButton):
            return "Lobby"
        case (.ja, .diveMenuButton):
            return "ロビー"
        case (.de, .diveMenuButton):
            return "Lobby"

        case (.en, .languageMenuLabel):
            return "Language"
        case (.ja, .languageMenuLabel):
            return "言語 / Language"
        case (.de, .languageMenuLabel):
            return "Sprache"

        // Errors
        case (.en, .emptyServerError):
            return "Please enter a server address (e.g. 127.0.0.1:7880)."
        case (.ja, .emptyServerError):
            return "接続先サーバーアドレスを入力してください（例: 127.0.0.1:7880）。"
        case (.de, .emptyServerError):
            return "Bitte gib eine Serveradresse ein (z. B. 127.0.0.1:7880)."

        case (.en, .roomHashFieldError):
            return "'#' is for Rooms (@handle#room). Use '~name' or '@owner~name' for a Field."
        case (.ja, .roomHashFieldError):
            return "`#` は Room の記号です。会場（Field）は `~name` または `@owner~name` の形で指定してください。"
        case (.de, .roomHashFieldError):
            return "‚#‘ ist für Rooms (@handle#room). Verwende ‚~name‘ oder ‚@owner~name‘ für ein Field."

        case (.en, .invalidFieldAddressError):
            return "Invalid Field address. Use '~name' or '@owner~name'."
        case (.ja, .invalidFieldAddressError):
            return "会場アドレスの形式が正しくありません（`~name` または `@owner~name`）。"
        case (.de, .invalidFieldAddressError):
            return "Ungültige Field-Adresse. Verwende ‚~name‘ oder ‚@owner~name‘."

        case (.en, .demoStartError):
            return "Could not start Built-in Club Demo."
        case (.ja, .demoStartError):
            return "内蔵クラブデモを起動できませんでした。"
        case (.de, .demoStartError):
            return "Integrierte Club-Demo konnte nicht gestartet werden."

        case (.en, .kdlReadErrorPrefix):
            return "Could not read selected KDL file"
        case (.ja, .kdlReadErrorPrefix):
            return "選択した KDL ファイルを読み込めませんでした"
        case (.de, .kdlReadErrorPrefix):
            return "Ausgewählte KDL-Datei konnte nicht gelesen werden"
        }
    }
}
