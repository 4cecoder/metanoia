import Foundation
import SwiftUI

struct SettingsScreen: View {
    @Environment(AppSettings.self) private var settings

    private var accent: Color {
        settings.resolvedAccentColor
    }

    private var appVersion: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.0.1"
    }

    private var buildNumber: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String ?? "1"
    }

    private var speedSummary: String {
        String(format: "%.1f×", settings.speechSpeed)
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                VStack(alignment: .leading, spacing: MetanoiaTheme.Spacing.xl) {
                    settingsHeader

                    settingsSection(
                        title: "Personalize",
                        subtitle: "Shape the way Metanoia sounds and reads."
                    ) {
                        SettingsGroup {
                            NavigationLink {
                                AudioSettingsView()
                            } label: {
                                SettingsRow(
                                    icon: "waveform",
                                    title: "Audio",
                                    subtitle: "Voice, speed, and playback",
                                    tint: accent
                                )
                            }

                            SettingsDivider()

                            NavigationLink {
                                ReaderSettingsView()
                            } label: {
                                SettingsRow(
                                    icon: "textformat.size",
                                    title: "Reader",
                                    subtitle: "Typography and reading options",
                                    tint: MetanoiaTheme.secondary
                                )
                            }
                        }
                    }

                    settingsSection(
                        title: "Appearance",
                        subtitle: "Make the library feel like your own study."
                    ) {
                        SettingsGroup {
                            Menu {
                                ForEach(ThemeMode.allCases, id: \.self) { mode in
                                    Button {
                                        settings.themeMode = mode
                                    } label: {
                                        Label(mode.displayName, systemImage: mode.icon)
                                    }
                                }
                            } label: {
                                ChoiceRow(
                                    icon: settings.themeMode.icon,
                                    title: "Theme",
                                    subtitle: "Use the system, light, or dark appearance",
                                    value: settings.themeMode.displayName,
                                    tint: MetanoiaTheme.accent
                                )
                            }

                            SettingsDivider()

                            Menu {
                                ForEach(["blue", "red", "orange", "yellow", "green", "purple", "pink", "teal", "indigo"], id: \.self) { colorName in
                                    Button {
                                        settings.accentColor = colorName
                                    } label: {
                                        Label {
                                            Text(colorName.capitalized)
                                        } icon: {
                                            Circle()
                                                .fill(accentColor(for: colorName))
                                        }
                                    }
                                }
                            } label: {
                                ChoiceRow(
                                    icon: "paintpalette.fill",
                                    title: "Accent Color",
                                    subtitle: "Choose the color used for actions and highlights",
                                    value: settings.accentColor.capitalized,
                                    tint: accent
                                )
                            }
                        }
                    }

                    settingsSection(
                        title: "Your Study",
                        subtitle: "See how your reading practice is taking shape."
                    ) {
                        SettingsGroup {
                            NavigationLink {
                                ReadingAnalyticsView()
                            } label: {
                                SettingsRow(
                                    icon: "chart.bar.xaxis",
                                    title: "Reading Analytics",
                                    subtitle: "Progress, streaks, and history",
                                    tint: MetanoiaTheme.accent
                                )
                            }
                        }
                    }

                    settingsSection(title: "About", subtitle: nil) {
                        SettingsGroup {
                            AboutHeader()
                            SettingsDivider()
                            MetadataRow(label: "Version", value: appVersion)
                            SettingsDivider()
                            MetadataRow(label: "Build", value: buildNumber)
                        }
                    }

                    Text("METANOIA  ·  READ DEEPLY")
                        .font(.system(size: 11, weight: .semibold, design: .rounded))
                        .tracking(1.6)
                        .foregroundStyle(MetanoiaTheme.textDim)
                        .frame(maxWidth: .infinity)
                        .padding(.top, MetanoiaTheme.Spacing.sm)
                }
                .padding(.horizontal, MetanoiaTheme.Spacing.lg)
                .padding(.top, MetanoiaTheme.Spacing.md)
                .padding(.bottom, MetanoiaTheme.Spacing.xxl)
            }
            .scrollIndicators(.hidden)
            .background(MetanoiaTheme.background.ignoresSafeArea())
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.large)
            .toolbarBackground(MetanoiaTheme.surface, for: .navigationBar)
            .toolbarColorScheme(.dark, for: .navigationBar)
        }
        .tint(accent)
    }

    private var settingsHeader: some View {
        VStack(alignment: .leading, spacing: MetanoiaTheme.Spacing.md) {
            HStack(alignment: .top) {
                VStack(alignment: .leading, spacing: MetanoiaTheme.Spacing.xs) {
                    Text("YOUR SPACE")
                        .font(.system(size: 11, weight: .bold, design: .rounded))
                        .tracking(1.8)
                        .foregroundStyle(accent)

                    Text("Read with intention.")
                        .font(.system(size: 30, weight: .bold, design: .serif))
                        .foregroundStyle(MetanoiaTheme.text)
                        .fixedSize(horizontal: false, vertical: true)
                }

                Spacer(minLength: MetanoiaTheme.Spacing.md)

                Image(systemName: "gearshape.2.fill")
                    .font(.system(size: 24, weight: .semibold))
                    .foregroundStyle(accent)
                    .frame(width: 56, height: 56)
                    .background(accent.opacity(0.16))
                    .clipShape(Circle())
            }

            Text("Tune your reading rhythm, audio, and visual atmosphere for a calmer study session.")
                .font(.system(size: 15, weight: .regular, design: .rounded))
                .foregroundStyle(MetanoiaTheme.text.opacity(0.78))
                .fixedSize(horizontal: false, vertical: true)

            HStack(spacing: MetanoiaTheme.Spacing.sm) {
                StatusPill(icon: settings.themeMode.icon, title: settings.themeMode.displayName, tint: accent)
                StatusPill(icon: "textformat.size", title: "\(Int(settings.englishFontSize)) pt", tint: MetanoiaTheme.secondary)
                StatusPill(icon: "speedometer", title: speedSummary, tint: MetanoiaTheme.accent)
            }
        }
        .padding(MetanoiaTheme.Spacing.xl)
        .background(
            LinearGradient(
                colors: [accent.opacity(0.24), MetanoiaTheme.surface, MetanoiaTheme.surface],
                startPoint: .topLeading,
                endPoint: .bottomTrailing
            )
        )
        .clipShape(RoundedRectangle(cornerRadius: MetanoiaTheme.CornerRadius.xl, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: MetanoiaTheme.CornerRadius.xl, style: .continuous)
                .stroke(accent.opacity(0.28), lineWidth: 1)
        }
    }

    @ViewBuilder
    private func settingsSection<Content: View>(
        title: String,
        subtitle: String?,
        @ViewBuilder content: () -> Content
    ) -> some View {
        VStack(alignment: .leading, spacing: MetanoiaTheme.Spacing.sm) {
            Text(title.uppercased())
                .font(.system(size: 12, weight: .bold, design: .rounded))
                .tracking(1.4)
                .foregroundStyle(MetanoiaTheme.textDim)

            if let subtitle {
                Text(subtitle)
                    .font(.system(size: 14, design: .rounded))
                    .foregroundStyle(MetanoiaTheme.textDim.opacity(0.9))
            }

            content()
                .padding(.top, MetanoiaTheme.Spacing.xs)
        }
    }

    private func accentColor(for name: String) -> Color {
        switch name {
        case "red": return .red
        case "orange": return .orange
        case "yellow": return .yellow
        case "green": return .green
        case "purple": return .purple
        case "pink": return .pink
        case "teal": return .teal
        case "indigo": return .indigo
        default: return .blue
        }
    }
}

private struct SettingsGroup<Content: View>: View {
    private let content: Content

    init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    var body: some View {
        VStack(spacing: 0) {
            content
        }
        .background(MetanoiaTheme.surface)
        .clipShape(RoundedRectangle(cornerRadius: MetanoiaTheme.CornerRadius.lg, style: .continuous))
        .overlay {
            RoundedRectangle(cornerRadius: MetanoiaTheme.CornerRadius.lg, style: .continuous)
                .stroke(MetanoiaTheme.surfaceBright.opacity(0.9), lineWidth: 1)
        }
    }
}

private struct SettingsDivider: View {
    var body: some View {
        Divider()
            .overlay(MetanoiaTheme.surfaceBright)
            .padding(.leading, 70)
    }
}

private struct SettingsIcon: View {
    let icon: String
    let tint: Color

    var body: some View {
        Image(systemName: icon)
            .font(.system(size: 17, weight: .semibold))
            .foregroundStyle(tint)
            .frame(width: 40, height: 40)
            .background(tint.opacity(0.15))
            .clipShape(RoundedRectangle(cornerRadius: MetanoiaTheme.CornerRadius.sm, style: .continuous))
    }
}

private struct SettingsRow: View {
    let icon: String
    let title: String
    let subtitle: String
    let tint: Color

    var body: some View {
        HStack(spacing: MetanoiaTheme.Spacing.md) {
            SettingsIcon(icon: icon, tint: tint)

            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(.system(size: 16, weight: .semibold, design: .rounded))
                    .foregroundStyle(MetanoiaTheme.text)

                Text(subtitle)
                    .font(.system(size: 13, design: .rounded))
                    .foregroundStyle(MetanoiaTheme.textDim)
                    .lineLimit(2)
            }

            Spacer(minLength: MetanoiaTheme.Spacing.sm)

            Image(systemName: "chevron.right")
                .font(.system(size: 12, weight: .bold))
                .foregroundStyle(MetanoiaTheme.textDim)
        }
        .padding(.horizontal, MetanoiaTheme.Spacing.lg)
        .padding(.vertical, 14)
        .contentShape(Rectangle())
    }
}

private struct ChoiceRow: View {
    let icon: String
    let title: String
    let subtitle: String
    let value: String
    let tint: Color

    var body: some View {
        HStack(spacing: MetanoiaTheme.Spacing.md) {
            SettingsIcon(icon: icon, tint: tint)

            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(.system(size: 16, weight: .semibold, design: .rounded))
                    .foregroundStyle(MetanoiaTheme.text)

                Text(subtitle)
                    .font(.system(size: 13, design: .rounded))
                    .foregroundStyle(MetanoiaTheme.textDim)
                    .lineLimit(2)
            }

            Spacer(minLength: MetanoiaTheme.Spacing.sm)

            HStack(spacing: 5) {
                Text(value)
                    .font(.system(size: 13, weight: .semibold, design: .rounded))
                    .foregroundStyle(tint)
                    .lineLimit(1)

                Image(systemName: "chevron.up.chevron.down")
                    .font(.system(size: 10, weight: .bold))
                    .foregroundStyle(MetanoiaTheme.textDim)
            }
        }
        .padding(.horizontal, MetanoiaTheme.Spacing.lg)
        .padding(.vertical, 14)
        .contentShape(Rectangle())
    }
}

private struct StatusPill: View {
    let icon: String
    let title: String
    let tint: Color

    var body: some View {
        HStack(spacing: 5) {
            Image(systemName: icon)
                .font(.system(size: 11, weight: .bold))
            Text(title)
                .font(.system(size: 12, weight: .semibold, design: .rounded))
        }
        .foregroundStyle(tint)
        .padding(.horizontal, 9)
        .padding(.vertical, 7)
        .background(tint.opacity(0.13))
        .clipShape(Capsule())
    }
}

private struct AboutHeader: View {
    var body: some View {
        HStack(spacing: MetanoiaTheme.Spacing.md) {
            Image(systemName: "book.closed.fill")
                .font(.system(size: 18, weight: .semibold))
                .foregroundStyle(MetanoiaTheme.primary)
                .frame(width: 40, height: 40)
                .background(MetanoiaTheme.primary.opacity(0.15))
                .clipShape(RoundedRectangle(cornerRadius: MetanoiaTheme.CornerRadius.sm, style: .continuous))

            VStack(alignment: .leading, spacing: 3) {
                Text("Metanoia")
                    .font(.system(size: 16, weight: .semibold, design: .rounded))
                    .foregroundStyle(MetanoiaTheme.text)
                Text("A thoughtful Bible study companion")
                    .font(.system(size: 13, design: .rounded))
                    .foregroundStyle(MetanoiaTheme.textDim)
            }

            Spacer()
        }
        .padding(.horizontal, MetanoiaTheme.Spacing.lg)
        .padding(.vertical, 14)
    }
}

private struct MetadataRow: View {
    let label: String
    let value: String

    var body: some View {
        HStack {
            Text(label)
                .font(.system(size: 14, weight: .medium, design: .rounded))
                .foregroundStyle(MetanoiaTheme.textDim)
            Spacer()
            Text(value)
                .font(.system(size: 14, weight: .semibold, design: .rounded))
                .foregroundStyle(MetanoiaTheme.text)
        }
        .padding(.horizontal, MetanoiaTheme.Spacing.lg)
        .padding(.vertical, 13)
    }
}

#Preview {
    SettingsScreen()
        .environment(AppSettings())
}
