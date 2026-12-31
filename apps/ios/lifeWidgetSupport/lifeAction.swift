import AppIntents
import Foundation

enum LifeDestination: String, AppEnum {
    case overview, capture, expense, note, reminder
    static let typeDisplayRepresentation: TypeDisplayRepresentation = "生活入口"
    static let caseDisplayRepresentations: [Self: DisplayRepresentation] = [
        .overview: "生活", .capture: "说一条备忘", .expense: "记账", .note: "写一条备忘", .reminder: "提醒"
    ]
}

struct OpenLife: OpenIntent {
    static let title: LocalizedStringResource = "打开生活"
    static let authenticationPolicy: IntentAuthenticationPolicy = .requiresAuthentication
    static var supportedModes: IntentModes { .foreground }

    @Parameter(title: "入口")
    var target: LifeDestination

    init() {}
    init(_ target: LifeDestination) { self.target = target }

    @MainActor
    func perform() async throws -> some IntentResult {
        #if !LIFE_WIDGET
        LifeLaunch.open(target)
        #endif
        return .result()
    }
}
