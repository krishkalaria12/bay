import ActivityKit
import SwiftUI
import WidgetKit

struct DownloadActivityWidget: Widget {
  private let destination = URL(string: "bay://downloads")!

  var body: some WidgetConfiguration {
    ActivityConfiguration(for: DownloadAttributes.self) { context in
      DownloadStatus(context: context)
        .padding()
        .widgetURL(destination)
    } dynamicIsland: { context in
      DynamicIsland {
        DynamicIslandExpandedRegion(.center) { DownloadStatus(context: context) }
      } compactLeading: {
        Image(systemName: context.symbol).accessibilityLabel(Text(verbatim: context.title))
      } compactTrailing: {
        DownloadCount(context: context)
      } minimal: {
        Image(systemName: context.symbol)
          .accessibilityLabel(Text(verbatim: context.title))
          .accessibilityValue(Text(verbatim: context.progressDescription))
      }
      .widgetURL(destination)
    }
  }
}

private extension ActivityViewContext where Attributes == DownloadAttributes {
  var symbol: String {
    switch state.phase {
    case .completed: return "checkmark.circle.fill"
    case .interrupted: return "exclamationmark.circle"
    case .active: return isStale ? "clock" : "arrow.down.circle"
    }
  }

  var title: String {
    switch state.phase {
    case .completed: return attributes.completed
    case .interrupted: return attributes.interrupted
    case .active: return isStale ? attributes.stale : attributes.downloading
    }
  }

  var progressDescription: String {
    guard state.phase == .active else { return state.bytes }
    guard !isStale else { return "" }
    return state.fraction?.formatted(.percent.precision(.fractionLength(0))) ?? state.bytes
  }
}

private struct DownloadCount: View {
  let context: ActivityViewContext<DownloadAttributes>

  var body: some View {
    let progress = context.progressDescription
    Text(verbatim: progress.isEmpty ? "Bay" : progress)
      .monospacedDigit()
      .lineLimit(1)
      .minimumScaleFactor(0.7)
  }
}

private struct DownloadStatus: View {
  let context: ActivityViewContext<DownloadAttributes>

  var body: some View {
    VStack(alignment: .leading) {
      HStack {
        Label(context.title, systemImage: context.symbol).font(.headline)
        Spacer()
        DownloadCount(context: context)
      }
      if !context.isStale, context.state.phase == .active, let fraction = context.state.fraction {
        ProgressView(value: fraction)
      }
    }
    // Announce one value even when the visual layout includes both a percentage and a bar.
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(Text(verbatim: context.title))
    .accessibilityValue(Text(verbatim: context.progressDescription))
    .accessibilityAddTraits(.isLink)
    .accessibilityIdentifier("download-activity")
  }
}
