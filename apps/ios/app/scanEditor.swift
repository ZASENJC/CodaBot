import UIKit

/// 扫描件整理：逐页调画面、旋转、裁边、排序，保存成可搜索的 PDF。识别在后台进行，不挡操作。
final class ScanEditor: UIViewController {
    private let commit: (LifeCommand) async throws -> Void
    private var waiting: [ScanInput]
    private var pages: [ScanPage] = []
    private var work: [UUID: Task<Void, Never>] = [:]
    private var loading: Task<Void, Never>?
    private var current = 0
    private var look = ScanLook.clear
    private var named = false
    /// 没能加入的内容，页面出现后说明一次。
    private var skipped: String?
    /// 保存分两步：等页面处理完时可以取消，开始写入后不能。
    private var saving: Task<Void, Never>?
    private var writing = false
    private var busy: Bool { saving != nil }
    private lazy var source = ScanSource(front: { [weak self] in self }, room: { [weak self] in
        ScanStudio.pageLimit - (self?.pages.count ?? 0)
    }) { [weak self] inputs, skipped in
        self?.append(inputs)
        self?.explain(skipped)
    }

    private let name = UITextField()
    private var pager: UICollectionView!
    private var strip: UICollectionView!
    private var pagerData: UICollectionViewDiffableDataSource<Int, UUID>!
    private var stripData: UICollectionViewDiffableDataSource<Int, UUID>!
    private let status = lifeLabel(.footnote, .secondaryLabel)
    private let tools = UIStackView()
    private var toolButtons: [UIButton] = []

    init(_ inputs: [ScanInput], skipped: String?, commit: @escaping (LifeCommand) async throws -> Void) {
        waiting = inputs
        self.skipped = skipped
        self.commit = commit
        super.init(nibName: nil, bundle: nil)
        isModalInPresentation = true
    }
    required init?(coder: NSCoder) { nil }
    deinit { loading?.cancel(); work.values.forEach { $0.cancel() } }

    override func viewDidLoad() {
        super.viewDidLoad()
        view.backgroundColor = .systemGroupedBackground
        navigationItem.leftBarButtonItem = buttonItem("xmark", "关闭") { [weak self] in self?.leave() }
        let save = UIBarButtonItem(title: "保存", primaryAction: touchAction { [weak self] _ in self?.save() })
        save.style = .prominent
        navigationItem.rightBarButtonItem = save
        name.placeholder = Self.defaultName
        name.font = .preferredFont(forTextStyle: .headline)
        name.textAlignment = .center
        name.returnKeyType = .done
        name.clearButtonMode = .whileEditing
        name.accessibilityLabel = "扫描件名称"
        name.addAction(UIAction { [weak self] _ in self?.named = true }, for: .editingChanged)
        name.addAction(UIAction { [weak self] _ in self?.name.resignFirstResponder() }, for: .editingDidEndOnExit)
        name.widthAnchor.constraint(equalToConstant: 210).isActive = true
        navigationItem.titleView = name
        build()
        append(waiting)
        waiting = []
    }

    override func viewDidAppear(_ animated: Bool) {
        super.viewDidAppear(animated)
        explain(skipped)
        skipped = nil
    }

    private func explain(_ message: String?) {
        guard let message else { return }
        Task { [weak self] in
            // 选择器可能还在收起，等它离开后再弹。
            for _ in 0..<30 where self?.presentedViewController != nil { try? await Task.sleep(for: .milliseconds(60)) }
            self?.showError(ServiceError(message))
        }
    }

    private static var defaultName: String { "扫描件 " + Date().formatted(.dateTime.month().day()) }

    private func build() {
        pager = UICollectionView(frame: .zero, collectionViewLayout: UICollectionViewCompositionalLayout { [weak self] _, _ in
            let full = NSCollectionLayoutSize(widthDimension: .fractionalWidth(1), heightDimension: .fractionalHeight(1))
            let group = NSCollectionLayoutGroup.horizontal(layoutSize: full, subitems: [NSCollectionLayoutItem(layoutSize: full)])
            let section = NSCollectionLayoutSection(group: group)
            section.orthogonalScrollingBehavior = .groupPaging
            section.visibleItemsInvalidationHandler = { [weak self] _, offset, environment in
                let width = environment.container.contentSize.width
                guard width > 0 else { return }
                self?.scrolled(to: Int((offset.x / width).rounded()))
            }
            return section
        })
        pager.isScrollEnabled = false
        pager.backgroundColor = .clear
        let flow = UICollectionViewFlowLayout()
        flow.scrollDirection = .horizontal
        flow.itemSize = CGSize(width: 52, height: 68)
        flow.minimumLineSpacing = 10
        strip = UICollectionView(frame: .zero, collectionViewLayout: flow)
        strip.backgroundColor = .clear
        strip.showsHorizontalScrollIndicator = false
        strip.contentInset = UIEdgeInsets(top: 0, left: 20, bottom: 0, right: 20)
        strip.delegate = self
        let large = UICollectionView.CellRegistration<ScanPageCell, UUID> { [weak self] cell, _, id in
            cell.show(self?.pages.first { $0.id == id }?.preview, large: true, selected: false)
        }
        let small = UICollectionView.CellRegistration<ScanPageCell, UUID> { [weak self] cell, path, id in
            guard let self else { return }
            cell.show(pages.first { $0.id == id }?.preview, large: false, selected: pages.indices.contains(current) && pages[current].id == id)
            cell.accessibilityLabel = "第 \(path.item + 1) 页"
            cell.accessibilityHint = "长按拖动可调整顺序"
            cell.accessibilityCustomActions = [(-1, "向前移"), (1, "向后移")].map { step, name in
                UIAccessibilityCustomAction(name: name) { [weak self] _ in self?.shift(id, by: step) ?? false }
            }
        }
        pagerData = UICollectionViewDiffableDataSource(collectionView: pager) { $0.dequeueConfiguredReusableCell(using: large, for: $1, item: $2) }
        stripData = UICollectionViewDiffableDataSource(collectionView: strip) { $0.dequeueConfiguredReusableCell(using: small, for: $1, item: $2) }
        stripData.reorderingHandlers.canReorderItem = { [weak self] _ in self?.busy == false }
        stripData.reorderingHandlers.didReorder = { [weak self] change in self?.reorder(change.finalSnapshot.itemIdentifiers) }
        strip.addGestureRecognizer(UILongPressGestureRecognizer(target: self, action: #selector(dragPage)))

        status.textAlignment = .center
        toolButtons = [
            tool("wand.and.rays", "画面", menu: true) {},
            tool("rotate.right", "旋转") { [weak self] in self?.edit { $0.turns += 1; $0.reading = nil } },
            tool("crop", "裁边") { [weak self] in self?.crop() },
            tool("trash", "删除") { [weak self] in self?.removePage() },
            tool("plus", "加页", menu: true) {}
        ]
        toolButtons.forEach(tools.addArrangedSubview)
        tools.distribution = .fillEqually
        toolButtons[4].menu = source.menu()
        for part in [pager!, status, strip!, tools] {
            part.translatesAutoresizingMaskIntoConstraints = false
            view.addSubview(part)
        }
        let safe = view.safeAreaLayoutGuide
        NSLayoutConstraint.activate([
            pager.leadingAnchor.constraint(equalTo: view.leadingAnchor), pager.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            pager.topAnchor.constraint(equalTo: safe.topAnchor, constant: 8), pager.bottomAnchor.constraint(equalTo: status.topAnchor, constant: -10),
            status.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 20), status.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -20),
            status.bottomAnchor.constraint(equalTo: strip.topAnchor, constant: -10),
            strip.leadingAnchor.constraint(equalTo: view.leadingAnchor), strip.trailingAnchor.constraint(equalTo: view.trailingAnchor),
            strip.heightAnchor.constraint(equalToConstant: 76), strip.bottomAnchor.constraint(equalTo: tools.topAnchor, constant: -8),
            tools.leadingAnchor.constraint(equalTo: safe.leadingAnchor, constant: 12), tools.trailingAnchor.constraint(equalTo: safe.trailingAnchor, constant: -12),
            tools.bottomAnchor.constraint(equalTo: safe.bottomAnchor, constant: -4)
        ])
    }

    private func tool(_ symbol: String, _ title: String, menu: Bool = false, action: @escaping () -> Void) -> UIButton {
        var style = UIButton.Configuration.plain()
        style.image = icon(symbol)
        style.imagePlacement = .top
        style.imagePadding = 5
        style.baseForegroundColor = .label
        style.contentInsets = .init(top: 8, leading: 2, bottom: 8, trailing: 2)
        style.preferredSymbolConfigurationForImage = .init(pointSize: 19, weight: .regular)
        var text = AttributedString(title)
        text.font = UIFontMetrics(forTextStyle: .caption1).scaledFont(for: .systemFont(ofSize: 11, weight: .medium), maximumPointSize: 16)
        style.attributedTitle = text
        let button = UIButton(configuration: style)
        button.accessibilityLabel = title
        button.preferredMenuElementOrder = .fixed
        if menu { button.enableTouchMenu() } else { button.addAction(touchAction { _ in action() }, for: .touchUpInside) }
        return button
    }

    // MARK: 页面

    private func append(_ inputs: [ScanInput]) {
        let first = pages.count, fresh = inputs.map { _ in ScanPage(look: look) }
        pages += fresh
        apply()
        if first > 0 { show(first) }
        let previous = loading
        // 逐页载入，避免同时解开多张高清图。
        loading = Task { [weak self] in
            await previous?.value
            for (input, page) in zip(inputs, fresh) {
                guard !Task.isCancelled else { return }
                do {
                    let data = try await input.load()
                    let quad = input.detect ? await ScanStudio.detect(data) : nil
                    guard let self, let index = pages.firstIndex(where: { $0.id == page.id }) else { continue }
                    pages[index].source = data
                    pages[index].quad = quad
                    process(page.id)
                    await work[page.id]?.value
                } catch {
                    guard let self else { return }
                    drop(page.id)
                    // 正在保存时由保存流程中止并说明，避免两个弹窗相互顶掉。
                    if !busy { showError(error) }
                }
            }
        }
    }

    /// 重做画面。裁边或旋转后文字位置变了，需要重新识别；只换画面时沿用已有结果。
    private func process(_ id: UUID) {
        let before = work[id]
        before?.cancel()
        work[id] = Task { [weak self] in
            // 上一次还没停下时等它算完，连着点不会叠在一起占内存。
            await before?.value
            guard !Task.isCancelled, let page = self?.pages.first(where: { $0.id == id }) else { return }
            let result = await ScanStudio.render(page)
            guard !Task.isCancelled, let self, let index = pages.firstIndex(where: { $0.id == id }) else { return }
            guard let done = result else {
                // 处理不了的页面移除并说明，不能留在列表里让保存一直等。
                drop(id)
                if !busy { showError(ServiceError("第 \(index + 1) 页处理失败，已移除")) }
                return
            }
            pages[index].jpeg = done.jpeg
            pages[index].preview = done.preview
            refresh([id])
            guard pages[index].reading == nil else { return }
            updateStatus()
            let reading = await ScanStudio.read(done.jpeg)
            guard !Task.isCancelled, let index = pages.firstIndex(where: { $0.id == id }) else { return }
            pages[index].reading = reading
            suggestName()
            updateStatus()
        }
    }

    private func edit(_ change: (inout ScanPage) -> Void) {
        guard pages.indices.contains(current), pages[current].source != nil, !busy else { return }
        change(&pages[current])
        process(pages[current].id)
    }

    private func apply() {
        var snapshot = NSDiffableDataSourceSnapshot<Int, UUID>()
        snapshot.appendSections([0])
        snapshot.appendItems(pages.map(\.id))
        pagerData.apply(snapshot, animatingDifferences: false)
        stripData.apply(snapshot, animatingDifferences: !UIAccessibility.isReduceMotionEnabled)
        updateStatus()
    }

    private func refresh(_ ids: [UUID]) {
        for data in [pagerData!, stripData!] {
            var snapshot = data.snapshot()
            snapshot.reconfigureItems(ids.filter { snapshot.indexOfItem($0) != nil })
            data.apply(snapshot, animatingDifferences: false)
        }
    }

    private func updateStatus() {
        let read = pages.filter { $0.reading != nil }.count
        let letters = pages.compactMap { $0.reading?.text.count }.reduce(0, +)
        let place = "第 \(current + 1) 页，共 \(pages.count) 页"
        status.text = pages.isEmpty ? nil : place + " · " + (read < pages.count ? "正在识别文字 \(read)/\(pages.count)" : letters > 0 ? "已识别 \(letters) 字" : "没有认出文字")
        let ready = pages.indices.contains(current) && pages[current].source != nil && !busy
        toolButtons.prefix(3).forEach { $0.isEnabled = ready }
        toolButtons[3].isEnabled = !pages.isEmpty && !busy
        toolButtons[4].isEnabled = pages.count < ScanStudio.pageLimit && !busy
        navigationItem.rightBarButtonItem?.isEnabled = !pages.isEmpty && !busy
        toolButtons[0].menu = lookMenu()
    }

    private func suggestName() {
        guard !named, name.text?.isEmpty != false, let reading = pages.first?.reading else { return }
        let first = reading.title ?? reading.text.split(whereSeparator: \.isNewline).first.map(String.init)
        guard let title = first?.replacingOccurrences(of: "\n", with: " ").trimmed, title.count >= 2 else { return }
        name.text = String(title.prefix(30))
    }

    private func scrolled(to index: Int) {
        guard index != current, pages.indices.contains(index) else { return }
        let old = current
        current = index
        // 布局回调里不能直接改动列表。
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            refresh([old, index].filter(pages.indices.contains).map { self.pages[$0].id })
            strip.scrollToItem(at: IndexPath(item: index, section: 0), at: .centeredHorizontally, animated: true)
            updateStatus()
        }
    }

    private func show(_ index: Int) {
        pager.scrollToItem(at: IndexPath(item: index, section: 0), at: .centeredHorizontally, animated: !UIAccessibility.isReduceMotionEnabled)
    }

    @objc private func dragPage(_ gesture: UILongPressGestureRecognizer) {
        let point = gesture.location(in: strip)
        switch gesture.state {
        case .began:
            guard let path = strip.indexPathForItem(at: point), strip.beginInteractiveMovementForItem(at: path) else { return }
            TouchFeedback.play(.press)
        case .changed: strip.updateInteractiveMovementTargetPosition(CGPoint(x: point.x, y: strip.bounds.midY))
        case .ended: strip.endInteractiveMovement()
        default: strip.cancelInteractiveMovement()
        }
    }

    /// 旁白用户用操作菜单调整顺序。
    private func shift(_ id: UUID, by step: Int) -> Bool {
        guard !busy, let index = pages.firstIndex(where: { $0.id == id }), pages.indices.contains(index + step) else { return false }
        var ids = pages.map(\.id)
        ids.swapAt(index, index + step)
        reorder(ids)
        apply()
        return true
    }

    private func reorder(_ ids: [UUID]) {
        let selected = pages.indices.contains(current) ? pages[current].id : nil
        pages.sort { (ids.firstIndex(of: $0.id) ?? 0) < (ids.firstIndex(of: $1.id) ?? 0) }
        var snapshot = NSDiffableDataSourceSnapshot<Int, UUID>()
        snapshot.appendSections([0])
        snapshot.appendItems(pages.map(\.id))
        pagerData.apply(snapshot, animatingDifferences: false)
        TouchFeedback.play(.selection)
        if let index = pages.firstIndex(where: { $0.id == selected }) { current = index; show(index) }
        updateStatus()
    }

    private func drop(_ id: UUID) {
        work.removeValue(forKey: id)?.cancel()
        pages.removeAll { $0.id == id }
        current = min(current, max(0, pages.count - 1))
        apply()
        refresh(pages.map(\.id))
    }

    private func removePage() {
        guard pages.indices.contains(current) else { return }
        let id = pages[current].id
        guard pages.count > 1 else { leave(); return }
        confirm("删除第 \(current + 1) 页？", button: "删除", destructive: true) { [weak self] in self?.drop(id) }
    }

    private func lookMenu() -> UIMenu {
        let now = pages.indices.contains(current) ? pages[current].look : look
        let choices = ScanLook.allCases.map { look in
            touchAction(.selection, title: look.title, image: icon(look.symbol), state: look == now ? .on : .off) { [weak self] _ in
                self?.edit { $0.look = look }
                self?.updateStatus()
            }
        }
        guard pages.count > 1 else { return UIMenu(children: choices) }
        let all = touchAction(title: "应用到全部页", image: icon("square.on.square")) { [weak self] _ in
            guard let self else { return }
            look = now
            let changed = pages.filter { $0.look != now }.map(\.id)
            for index in pages.indices where pages[index].look != now {
                pages[index].look = now
                // 清空旧画面，保存会等到全部重做完。
                pages[index].jpeg = nil
            }
            // 逐页重做，避免同时解开多张高清图。
            Task { [weak self] in
                for id in changed {
                    guard let self, pages.contains(where: { $0.id == id && $0.source != nil }) else { continue }
                    process(id)
                    await work[id]?.value
                }
            }
        }
        return UIMenu(children: [UIMenu(options: .displayInline, children: choices), all])
    }

    private func crop() {
        guard pages.indices.contains(current), let source = pages[current].source else { return }
        let id = pages[current].id
        let page = ScanCrop(source, quad: pages[current].quad) { [weak self] quad in
            guard let self, let index = pages.firstIndex(where: { $0.id == id }), pages[index].quad != quad else { return }
            pages[index].quad = quad
            pages[index].reading = nil
            process(id)
        }
        let navigation = PageNavigation(rootViewController: page)
        navigation.modalPresentationStyle = .fullScreen
        present(navigation, animated: true)
    }

    // MARK: 保存

    private func leave() {
        guard !writing else { return }
        // 等待页面载入时点关闭只取消这次保存，内容还在。
        if let saving { saving.cancel(); return }
        guard !pages.isEmpty else { dismiss(animated: true); return }
        confirm("丢弃这份扫描件？", button: "丢弃", destructive: true) { [weak self] in self?.dismiss(animated: true) }
    }

    private func save() {
        guard !pages.isEmpty, !busy else { return }
        view.endEditing(true)
        let spinner = UIActivityIndicatorView(style: .medium)
        spinner.startAnimating()
        let button = navigationItem.rightBarButtonItem
        navigationItem.rightBarButtonItem = UIBarButtonItem(customView: spinner)
        let expected = pages.map(\.id)
        saving = performTask { [self] in
            defer {
                saving = nil
                writing = false
                navigationItem.rightBarButtonItem = button
                updateStatus()
            }
            // 有页面载入失败被移除时不能悄悄存成缺页的文件。
            func check() throws {
                guard pages.map(\.id) == expected else { throw ServiceError("有页面没有载入成功，请核对后再保存") }
            }
            while pages.contains(where: { $0.jpeg == nil || $0.reading == nil }) {
                try await Task.sleep(for: .milliseconds(80))
                try check()
            }
            for id in expected { await work[id]?.value }
            try check()
            try Task.checkCancellation()
            writing = true
            let sheets = pages.compactMap { page in page.jpeg.map { PagedPDF.Page(image: $0, lines: page.reading?.lines ?? []) } }
            let pdf = try await Task.detached(priority: .userInitiated) { try PagedPDF.fit(sheets, limit: 16 * 1024 * 1024) }.value
            // 附件名按字节限长，标题一并收在六十字内。
            let title = String((name.text?.trimmed.nilIfEmpty ?? Self.defaultName).prefix(60))
            var entry = LifeEntry(kind: "scan", title: title, at: Life.millis(Date()))
            entry.body = Life.clip(pages.compactMap { $0.reading?.text.trimmed.nilIfEmpty }.joined(separator: "\n\n")).nilIfEmpty
            let file = title.components(separatedBy: CharacterSet(charactersIn: "/\\:").union(.controlCharacters)).joined(separator: " ")
            try await commit(LifeCommand(action: "save", items: [entry], upload: LifeUpload(name: file + ".pdf", content: pdf.base64EncodedString())))
            TouchFeedback.play(.success, from: self)
            dismiss(animated: true)
        }
        updateStatus()
    }
}

extension ScanEditor: UICollectionViewDelegate {
    func collectionView(_ collectionView: UICollectionView, didSelectItemAt indexPath: IndexPath) {
        collectionView.deselectItem(at: indexPath, animated: false)
        TouchFeedback.play(.selection)
        show(indexPath.item)
    }
}

private final class ScanPageCell: UICollectionViewCell {
    private let paper = UIImageView()
    private let spinner = UIActivityIndicatorView(style: .medium)

    override init(frame: CGRect) {
        super.init(frame: frame)
        paper.contentMode = .scaleAspectFit
        paper.clipsToBounds = true
        contentView.addSubview(paper)
        contentView.addSubview(spinner)
        isAccessibilityElement = true
        accessibilityTraits = [.image, .button]
    }
    required init?(coder: NSCoder) { nil }

    func show(_ image: UIImage?, large: Bool, selected: Bool) {
        paper.image = image
        paper.backgroundColor = image == nil ? .secondarySystemGroupedBackground : .clear
        paper.contentMode = large ? .scaleAspectFit : .scaleAspectFill
        paper.layer.cornerRadius = large ? 6 : 9
        paper.layer.borderWidth = large ? 0 : selected ? 2.5 : 0.5
        paper.layer.borderColor = (selected ? UIColor.label : .separator).resolvedColor(with: traitCollection).cgColor
        if image == nil { spinner.startAnimating() } else { spinner.stopAnimating() }
        inset = large ? 20 : 0
        if large { accessibilityLabel = "当前页" }
        setNeedsLayout()
    }
    private var inset: CGFloat = 0

    override func layoutSubviews() {
        super.layoutSubviews()
        var frame = contentView.bounds.insetBy(dx: inset, dy: 0)
        // 大图贴合图片本身，圆角和边界才落在纸张上。
        if inset > 0, let size = paper.image?.size, size.width > 0 {
            let ratio = min(frame.width / size.width, frame.height / size.height)
            let fit = CGSize(width: size.width * ratio, height: size.height * ratio)
            frame = CGRect(x: frame.midX - fit.width / 2, y: frame.midY - fit.height / 2, width: fit.width, height: fit.height)
        }
        paper.frame = frame
        spinner.center = CGPoint(x: contentView.bounds.midX, y: contentView.bounds.midY)
    }
}
