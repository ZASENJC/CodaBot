import AVFoundation
import UIKit

/// 说一句话记账。听写只用本机模型，再由宿主按口语规则拆成账单，全程不联网。
final class BillVoice: UIView {
    /// 听到能用的内容就给出结果，边说边填。fresh 表示话有变化，ended 表示说完了。
    var heard: ((_ items: [LifeEntry], _ fresh: Bool, _ ended: Bool) -> Void)?
    var starting: (() -> Void)?
    private enum Phase { case idle, opening, listening, finishing }
    private var phase = Phase.idle
    var busy: Bool { phase != .idle }
    /// 每说一次换一个。旧一轮的识别和解析晚到时一律作废。
    private var round = UUID()
    private let speech = SpeechInput()
    private let light = ComposerLight()
    private let wave = MemoWave()
    private let label = lifeLabel(.callout, .secondaryLabel, lines: 0)
    private let button = UIButton(configuration: .filled())
    private var text = ""
    private var told: String?
    private var parsing: Task<Void, Never>?
    private var quiet: Task<Void, Never>?
    private var deadline: Task<Void, Never>?
    private static let words = ["块", "毛", "微信", "支付宝", "花呗", "信用卡", "招行", "现金", "打车", "外卖", "奶茶", "话费", "停车费",
                                "加油", "报销", "退款", "工资", "两百", "三块五", "一百二"]

    private static let hint = "说一句，自动填好"

    init() {
        super.init(frame: .zero)
        layer.cornerRadius = LifeCard.radius
        layer.cornerCurve = .continuous
        clipsToBounds = true
        wave.isHidden = true
        button.configuration?.cornerStyle = .capsule
        button.configuration?.preferredSymbolConfigurationForImage = .init(pointSize: 16, weight: .semibold)
        button.addAction(UIAction { [weak self] _ in self?.toggle() }, for: .touchUpInside)
        let row = UIStackView(arrangedSubviews: [label, button])
        row.alignment = .center
        row.spacing = 12
        let column = UIStackView(arrangedSubviews: [row, wave])
        column.axis = .vertical
        column.spacing = 6
        for part in [light, column] {
            part.translatesAutoresizingMaskIntoConstraints = false
            addSubview(part)
        }
        NSLayoutConstraint.activate([
            light.leadingAnchor.constraint(equalTo: leadingAnchor), light.trailingAnchor.constraint(equalTo: trailingAnchor),
            light.bottomAnchor.constraint(equalTo: bottomAnchor), light.heightAnchor.constraint(equalToConstant: 96),
            column.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 18), column.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            column.topAnchor.constraint(equalTo: topAnchor, constant: 8), column.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -8),
            button.widthAnchor.constraint(equalToConstant: 44), button.heightAnchor.constraint(equalToConstant: 44),
            wave.heightAnchor.constraint(equalToConstant: 38)
        ])
        let center = NotificationCenter.default
        for name in [UIApplication.didEnterBackgroundNotification, AVAudioSession.interruptionNotification, .AVAudioEngineConfigurationChange] {
            center.addObserver(self, selector: #selector(interrupted), name: name, object: nil)
        }
        say(Self.hint)
        refresh()
    }
    required init?(coder: NSCoder) { nil }

    private func say(_ message: String, plain: Bool = false) {
        label.text = message
        label.textColor = plain ? .label : .secondaryLabel
    }

    private func refresh() {
        let busy = phase != .idle
        // 收音时和备忘录面板一样是黑底，波形才亮得起来。
        overrideUserInterfaceStyle = busy ? .dark : .unspecified
        backgroundColor = busy ? .black : .secondarySystemGroupedBackground
        wave.isHidden = !busy
        wave.active = phase == .opening || phase == .listening
        light.set(active: busy, listening: busy)
        light.isHidden = !busy
        button.isEnabled = phase != .finishing
        button.configuration?.image = icon(busy ? "stop.fill" : "mic.fill")
        button.configuration?.baseBackgroundColor = .label
        button.configuration?.baseForegroundColor = .systemBackground
        button.accessibilityLabel = busy ? "说完了" : text.isEmpty ? "说一句记账" : "重新说"
    }

    private func change(_ next: Phase) {
        phase = next
        UIView.animate(springDuration: 0.4, bounce: 0.1, options: .allowUserInteraction) {
            self.refresh()
            self.superview?.superview?.layoutIfNeeded()
        }
    }

    private func toggle() {
        if phase == .idle { TouchFeedback.play(.press); start() }
        else { TouchFeedback.play(.stop); stop() }
    }

    func start() {
        guard phase == .idle else { return }
        starting?()
        let round = UUID()
        self.round = round
        (text, told) = ("", nil)
        say("如：昨天和同事吃火锅花了一百二")
        change(.opening)
        // 一直没开口就停下，不让麦克风空开着。
        rest(12)
        Task { [weak self, speech] in
            do {
                try await speech.begin(local: true, hints: Self.words, level: { [weak self] value in
                    self?.wave.push(value)
                    self?.light.adjustLevel(value)
                }) { [weak self] text, final, error in
                    if self?.round == round { self?.receive(text, final, error) }
                }
                guard let self, self.round == round, phase == .opening else { return }
                phase = .listening
            } catch {
                guard let self, self.round == round else { return }
                cancel()
                if !(error is CancellationError) { say(error.localizedDescription) }
            }
        }
    }

    private func rest(_ seconds: Double) {
        quiet?.cancel()
        quiet = Task { [weak self] in
            try? await Task.sleep(for: .seconds(seconds))
            if !Task.isCancelled { self?.stop() }
        }
    }

    private func receive(_ next: String?, _ final: Bool, _ error: Error?) {
        guard phase != .idle else { return }
        if let next, next != text {
            text = next
            say(next, plain: true)
            understand()
            // 说完一会儿没有新内容，就当说完了。
            rest(2)
        }
        if final { settle(error) }
    }

    /// 停顿一下就解析，金额和分类跟着话音填进表单。
    private func understand(ended: Bool = false) {
        parsing?.cancel()
        let text = text, round = round
        parsing = Task { [weak self] in
            if !ended { try? await Task.sleep(for: .milliseconds(260)) }
            guard !Task.isCancelled else { return }
            do {
                let items = try await Life.run(LifeCommand(action: "preview", text: text, kind: "expense", origin: "voice")).items
                guard !Task.isCancelled, let self, self.round == round else { return }
                let fresh = told != text
                told = text
                heard?(items, fresh, ended)
            } catch {
                guard ended, !Task.isCancelled, let self, self.round == round else { return }
                say("“" + text + "”\n" + error.localizedDescription)
            }
        }
    }

    func stop() {
        guard phase == .opening || phase == .listening else { return }
        quiet?.cancel()
        guard speech.recording else { cancel(); return }
        change(.finishing)
        speech.finish()
        // 识别收尾偶尔没有回应，用已经听到的内容。一个字都还没出来时，可能在首次装载模型，多等一会儿。
        let limit = text.isEmpty ? 6.0 : 2.5
        deadline = Task { [weak self] in
            try? await Task.sleep(for: .seconds(limit))
            guard !Task.isCancelled, let self, phase == .finishing else { return }
            speech.cancel()
            settle(nil)
        }
    }

    private func settle(_ error: Error?) {
        for task in [quiet, deadline] { task?.cancel() }
        change(.idle)
        guard !text.isEmpty else {
            say(error?.localizedDescription ?? "没听清，再说一次")
            return
        }
        say("“" + text + "”")
        understand(ended: true)
    }

    /// 停下并作废这一轮，还没给出的结果不再送出。
    func cancel() {
        round = UUID()
        for task in [parsing, quiet, deadline] { task?.cancel() }
        speech.cancel()
        guard phase != .idle else { return }
        say(text.isEmpty ? Self.hint : "“" + text + "”")
        change(.idle)
    }

    @objc private func interrupted(_ note: Notification) {
        Task { @MainActor [weak self] in
            guard let self, note.name == UIApplication.didEnterBackgroundNotification || speech.stalled else { return }
            stop()
        }
    }
}

/// 一句话里说了好几笔时，先列出来核对，再一起入账。
final class SpokenBills: UIViewController, UICollectionViewDelegate {
    private var rows: [(id: UUID, entry: LifeEntry)]
    private let write: (LifeCommand) async throws -> Void
    private var list: UICollectionView!
    private var source: UICollectionViewDiffableDataSource<Int, UUID>!
    private var saving = false

    init(_ entries: [LifeEntry], write: @escaping (LifeCommand) async throws -> Void) {
        rows = entries.map { (UUID(), $0) }
        self.write = write
        super.init(nibName: nil, bundle: nil)
    }
    required init?(coder: NSCoder) { nil }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        let save = UIBarButtonItem(title: "入账", primaryAction: touchAction { [weak self] _ in self?.save() })
        save.style = .prominent
        navigationItem.rightBarButtonItem = save
        var config = UICollectionLayoutListConfiguration(appearance: .insetGrouped)
        config.trailingSwipeActionsConfigurationProvider = { [weak self] path in
            UISwipeActionsConfiguration(actions: [UIContextualAction(style: .destructive, title: "不记这笔") { _, _, done in
                done(true)
                self?.rows.remove(at: path.item)
                self?.display()
            }])
        }
        list = UICollectionView(frame: view.bounds, collectionViewLayout: UICollectionViewCompositionalLayout.list(using: config))
        list.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        list.backgroundColor = .clear
        list.delegate = self
        view.addSubview(list)
        let cell = UICollectionView.CellRegistration<LifeRowCell, UUID> { [weak self] cell, _, id in
            if let entry = self?.rows.first(where: { $0.id == id })?.entry { cell.show(entry) }
        }
        source = UICollectionViewDiffableDataSource(collectionView: list) { $0.dequeueConfiguredReusableCell(using: cell, for: $1, item: $2) }
        display()
    }

    private func display(_ changed: [UUID] = []) {
        guard !rows.isEmpty else { navigationController?.popViewController(animated: true); return }
        var snapshot = NSDiffableDataSourceSnapshot<Int, UUID>()
        snapshot.appendSections([0])
        snapshot.appendItems(rows.map(\.id))
        snapshot.reconfigureItems(changed)
        source.apply(snapshot, animatingDifferences: viewIfLoaded?.window != nil)
        // 有收有支时相加没有意义，只写笔数。
        let kinds = Set(rows.map(\.entry.kind)), sum = rows.compactMap(\.entry.cents).reduce(0, +)
        title = "\(rows.count) 笔" + (kinds.count == 1 ? " · " + Life.money(sum) : "")
    }

    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: true)
        let row = rows[indexPath.item]
        TouchFeedback.play(.selection)
        sheet(LifeEditor(row.entry) { [weak self] change in
            guard let self, let index = rows.firstIndex(where: { $0.id == row.id }), let entry = change.items?.first else { throw CancellationError() }
            rows[index].entry = entry
            display([row.id])
        })
    }

    private func save() {
        guard !saving else { return }
        saving = true
        view.isUserInteractionEnabled = false
        performTask { [self] in
            defer { saving = false; view.isUserInteractionEnabled = true }
            let entries = rows.map(\.entry)
            // 本人已逐笔看过。对方不明的转账仍按待确认保存。
            let confirmed = entries.indices.filter { Life.isBill(entries[$0].kind) && entries[$0].pending != true }
            try await write(LifeCommand(action: "save", items: entries, origin: "voice", confirmedRows: confirmed.isEmpty ? nil : confirmed))
            TouchFeedback.play(.success, from: self)
            dismiss(animated: true)
        }
    }
}
