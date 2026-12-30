import AppIntents
import SwiftUI
import WidgetKit

private struct DayEntry: TimelineEntry {
    let date: Date
    let value: LifeOverview?
}

private struct OverviewProvider: TimelineProvider {
    func placeholder(in context: Context) -> DayEntry { DayEntry(date: Date(), value: nil) }
    func getSnapshot(in context: Context, completion: @escaping (DayEntry) -> Void) {
        completion(entry())
    }
    func getTimeline(in context: Context, completion: @escaping (Timeline<DayEntry>) -> Void) {
        let current = entry()
        let midnight = Calendar.current.dateInterval(of: .day, for: current.date)?.end ?? current.date.addingTimeInterval(86400)
        completion(Timeline(entries: [current, DayEntry(date: midnight, value: nil)], policy: .after(midnight)))
    }
    private func entry() -> DayEntry {
        let now = Date()
        guard let group = Bundle.main.object(forInfoDictionaryKey: "lifeGroup") as? String,
              let root = FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: group),
              let data = try? Data(contentsOf: root.appendingPathComponent("pending/overview.json")),
              let daily = try? JSONDecoder().decode(LifeOverview.self, from: data),
              Calendar.current.isDate(Date(timeIntervalSince1970: Double(daily.day) / 1000), inSameDayAs: now)
        else { return DayEntry(date: now, value: nil) }
        return DayEntry(date: now, value: daily)
    }
}

private struct DayView: View {
    let entry: DayEntry
    @Environment(\.widgetFamily) var family

    var body: some View {
        Group {
            if family == .accessoryCircular {
                Button(intent: OpenLife(.capture)) { Image(systemName: "square.and.pencil") }
                    .accessibilityLabel("一句话记录")
            } else if family == .accessoryRectangular {
                Button(intent: OpenLife(.overview)) {
                    if let value = entry.value {
                        Label("今日待办 \(value.pending)", systemImage: "checklist").privacySensitive()
                    } else { Label("打开生活", systemImage: "calendar") }
                }
            } else {
                VStack(alignment: .leading, spacing: 8) {
                    Button(intent: OpenLife(.overview)) {
                        HStack {
                            Text("今日生活").font(.headline)
                            Spacer()
                            Image(systemName: "arrow.up.right")
                        }
                    }
                    if let value = entry.value {
                        VStack(alignment: .leading, spacing: 3) {
                            Text((Decimal(value.expense) / 100).formatted(.currency(code: "CNY")))
                                .font(.title2.bold()).minimumScaleFactor(0.6).lineLimit(1)
                            Text("净支出 · 待办 \(value.pending)").font(.caption).foregroundStyle(.secondary)
                        }.privacySensitive()
                    }
                    Spacer(minLength: 0)
                    HStack {
                        action("记账", "creditcard", .expense)
                        Spacer()
                        action("备忘", "square.and.pencil", .note)
                        Spacer()
                        action("提醒", "bell", .reminder)
                    }
                }
            }
        }
        .buttonStyle(.plain)
        .containerBackground(.fill.tertiary, for: .widget)
    }

    private func action(_ title: String, _ symbol: String, _ target: LifeDestination) -> some View {
        Button(intent: OpenLife(target)) {
            if family == .systemSmall { Image(systemName: symbol).frame(minWidth: 30, minHeight: 32) }
            else { Label(title, systemImage: symbol).font(.subheadline) }
        }.accessibilityLabel(title)
    }
}

private struct LifeWidget: Widget {
    var body: some WidgetConfiguration {
        StaticConfiguration(kind: "lifeToday", provider: OverviewProvider()) { entry in
            DayView(entry: entry)
        }
        .configurationDisplayName("今日生活")
        .description("查看当天净支出和待办，快速记账、写备忘或设提醒。")
        .supportedFamilies([.systemSmall, .systemMedium, .accessoryCircular, .accessoryRectangular])
    }
}

private struct LifeControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "lifeCapture") {
            ControlWidgetButton(action: OpenLife(.capture)) {
                Label("一句话记录", systemImage: "square.and.pencil")
            }
        }.displayName("一句话记录")
    }
}

private struct ExpenseControl: ControlWidget {
    var body: some ControlWidgetConfiguration {
        StaticControlConfiguration(kind: "lifeExpense") {
            ControlWidgetButton(action: OpenLife(.expense)) {
                Label("快速记账", systemImage: "creditcard")
            }
        }.displayName("快速记账")
    }
}

@main
struct LifeWidgets: WidgetBundle {
    var body: some Widget {
        LifeWidget()
        LifeControl()
        ExpenseControl()
    }
}
