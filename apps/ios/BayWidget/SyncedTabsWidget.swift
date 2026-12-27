import AppIntents
import SwiftUI
import WidgetKit

@available(iOS 17.0, *)
private struct Source: AppEntity {
  static let typeDisplayRepresentation: TypeDisplayRepresentation = "Device and Space"
  static let defaultQuery = Sources()
  let id: String
  let label: String
  var displayRepresentation: DisplayRepresentation { DisplayRepresentation(title: "\(label)") }
}

@available(iOS 17.0, *)
private struct Sources: EntityQuery {
  func suggestedEntities() async throws -> [Source] {
    TabSnapshot.read()?.groups?.map { Source(id: $0.id, label: $0.label) } ?? []
  }

  func entities(for identifiers: [String]) async throws -> [Source] {
    let groups = TabSnapshot.read()?.groups
    return identifiers.map { id in
      Source(id: id, label: groups?.first(where: { $0.id == id })?.label ?? String(localized: "Synced tabs"))
    }
  }
}

@available(iOS 17.0, *)
private struct ChooseTabs: WidgetConfigurationIntent {
  static let title: LocalizedStringResource = "Synced tabs"
  @Parameter(title: "Device and Space") var source: Source?
}

private struct TabEntry: TimelineEntry {
  let date = Date()
  var display: TabSnapshot.Display?
}

@available(iOS 17.0, *)
private struct TabProvider: AppIntentTimelineProvider {
  func placeholder(in context: Context) -> TabEntry { TabEntry() }

  func snapshot(for configuration: ChooseTabs, in context: Context) async -> TabEntry {
    guard !context.isPreview else { return TabEntry() }
    return TabEntry(display: TabSnapshot.read()?.display(configuration.source?.id))
  }

  func timeline(for configuration: ChooseTabs, in context: Context) async -> Timeline<TabEntry> {
    let entry = await snapshot(for: configuration, in: context)
    return Timeline(entries: [entry], policy: .after(Date().addingTimeInterval(1800)))
  }
}

@available(iOS 17.0, *)
struct SyncedTabsWidget: Widget {
  var body: some WidgetConfiguration {
    AppIntentConfiguration(kind: TabSnapshot.kind, intent: ChooseTabs.self, provider: TabProvider()) { entry in
      TabList(entry: entry).containerBackground(for: .widget) { BayBackground() }
    }
    .configurationDisplayName("Synced tabs")
    .description("Continue reading from another device.")
    .supportedFamilies([.systemMedium, .systemLarge])
    .disfavoredLocations([.standBy, .iPhoneWidgetsOnMac], for: [.systemMedium, .systemLarge])
  }
}

private struct TabList: View {
  @Environment(\.redactionReasons) private var redaction
  @Environment(\.isLuminanceReduced) private var dimmed
  @Environment(\.showsWidgetContainerBackground) private var showsBackground
  @Environment(\.dynamicTypeSize) private var size
  @Environment(\.widgetFamily) private var family
  let entry: TabEntry

  var body: some View {
    // Never put a title or its accessibility label into a hidden, dimmed or preview presentation.
    if redaction.contains(.privacy) || redaction.contains(.placeholder) || dimmed || !showsBackground {
      shortcut("locked")
    } else {
      switch entry.display {
      case .none: shortcut("devices")
      case .action(let title, let path): action(title, path)
      case .tabs(let group): tabs(group)
      }
    }
  }

  private func shortcut(_ path: String) -> some View {
    Label("Synced tabs", systemImage: "laptopcomputer")
      .accessibilityIdentifier("widget-\(path)")
      .widgetURL(URL(string: "bay://synced/\(path)"))
  }

  private func tabs(_ group: TabSnapshot.Group) -> some View {
    let limit = size.isAccessibilitySize && family == .systemMedium ? 1 : 3
    return VStack(alignment: .leading, spacing: 4) {
      HStack {
        Label(group.label, systemImage: "laptopcomputer").font(.subheadline.bold())
        Spacer(minLength: 4)
        if group.seen.timeIntervalSince1970 > 0 {
          Text(group.seen, style: .relative).foregroundStyle(.secondary).font(.caption)
        }
      }
      .accessibilityElement(children: .combine)
      .accessibilityAddTraits(.isHeader)
      ForEach(Array(group.rows.prefix(limit))) { row in
        if let destination = URL(string: "bay://synced/\(row.id)") {
          Link(destination: destination) {
            HStack {
              Text(verbatim: row.title).font(.subheadline.weight(.medium)).layoutPriority(1)
              Spacer(minLength: 4)
              Text(verbatim: row.detail).font(.caption).foregroundStyle(.secondary)
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .contentShape(Rectangle())
          }
          .accessibilityLabel(Text(verbatim: row.title))
          .accessibilityValue(Text(verbatim: row.detail))
          .accessibilityIdentifier("widget-tab-\(group.rows.firstIndex(of: row) ?? 0)")
        }
      }
    }
    .privacySensitive()
    .lineLimit(1)
    .widgetURL(URL(string: "bay://synced/devices"))
  }

  private func action(_ title: String, _ path: String) -> some View {
    Link(destination: URL(string: "bay://synced/\(path)")!) {
      Label(title, systemImage: "arrow.triangle.2.circlepath").font(.headline)
    }
    .accessibilityIdentifier("widget-\(path)")
  }
}
