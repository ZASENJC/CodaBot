import UIKit

/// 生活表单的一行。名称在左、控件在右，长内容上下排列。相邻的行由 groupRows 拼成一张卡片。
final class LifeFormRow: UIView {
    private let line = UIView()
    fileprivate var first = true { didSet { line.isHidden = first } }

    init(_ title: String?, _ control: UIView) {
        super.init(frame: .zero)
        backgroundColor = .secondarySystemGroupedBackground
        layer.cornerCurve = .continuous
        let large = UITraitCollection.current.preferredContentSizeCategory.isAccessibilityCategory
        // 正文、说明和分段选择需要整行宽度。
        let tall = control is UITextView || control is UILabel || control is UISegmentedControl || (large && !(control is UISwitch))
        let row = UIStackView()
        row.spacing = tall ? 8 : 14
        row.axis = tall ? .vertical : .horizontal
        row.alignment = tall ? .fill : .center
        if let title {
            let label = lifeLabel(tall ? .footnote : .body, tall ? .secondaryLabel : .label, lines: 0)
            label.text = title
            label.isAccessibilityElement = false
            label.setContentHuggingPriority(control is UITextField ? .required : .defaultLow, for: .horizontal)
            label.setContentCompressionResistancePriority(control is UITextField ? .required : .init(740), for: .horizontal)
            row.addArrangedSubview(label)
        }
        if let field = control as? UITextField {
            field.borderStyle = .none
            field.textAlignment = tall ? .natural : .right
            field.font = .preferredFont(forTextStyle: .body)
            field.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        }
        if let button = control as? UIButton, title != nil {
            button.contentHorizontalAlignment = tall ? .leading : .trailing
        }
        row.addArrangedSubview(control)
        line.backgroundColor = .separator
        for part in [row, line] {
            part.translatesAutoresizingMaskIntoConstraints = false
            addSubview(part)
        }
        NSLayoutConstraint.activate([
            row.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16), row.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -16),
            row.topAnchor.constraint(equalTo: topAnchor, constant: 8), row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -8),
            heightAnchor.constraint(greaterThanOrEqualToConstant: 52),
            line.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 16), line.trailingAnchor.constraint(equalTo: trailingAnchor),
            line.topAnchor.constraint(equalTo: topAnchor), line.heightAnchor.constraint(equalToConstant: 0.5)
        ])
        // 点行内任意位置都能开始输入。
        if control is UITextField || control is UITextView { addGestureRecognizer(UITapGestureRecognizer(target: control, action: #selector(becomeFirstResponder))) }
    }
    required init?(coder: NSCoder) { nil }

    fileprivate func round(first: Bool, last: Bool) {
        self.first = first
        layer.cornerRadius = first || last ? 18 : 0
        var corners: CACornerMask = []
        if first { corners.formUnion([.layerMinXMinYCorner, .layerMaxXMinYCorner]) }
        if last { corners.formUnion([.layerMinXMaxYCorner, .layerMaxXMaxYCorner]) }
        layer.maskedCorners = corners
    }
}

extension UIStackView {
    func lifeField(_ title: String, _ control: UIView) {
        control.accessibilityLabel = title
        addArrangedSubview(LifeFormRow(title, control))
    }

    /// 整行都是一个操作的按钮行。
    func lifeAction(_ title: String, _ symbol: String, destructive: Bool = false, action: @escaping () -> Void) {
        var style = UIButton.Configuration.plain()
        style.title = title
        style.image = icon(symbol)
        style.imagePadding = 12
        style.contentInsets = .init(top: 7, leading: 0, bottom: 7, trailing: 0)
        style.baseForegroundColor = destructive ? .systemRed : .label
        style.titleTextAttributesTransformer = UIConfigurationTextAttributesTransformer { attributes in
            var next = attributes
            next.font = .preferredFont(forTextStyle: .body)
            return next
        }
        let button = UIButton(configuration: style, primaryAction: touchAction { _ in action() })
        button.contentHorizontalAlignment = .leading
        addArrangedSubview(LifeFormRow(nil, button))
    }

    /// 连续的表单行拼成一张卡片，行间不留缝。
    func groupRows() {
        let views = arrangedSubviews.filter { !$0.isHidden }
        for (index, view) in views.enumerated() {
            let next = views.indices.contains(index + 1) ? views[index + 1] : nil
            guard let row = view as? LifeFormRow else { setCustomSpacing(UIStackView.spacingUseDefault, after: view); continue }
            row.round(first: index == 0 || !(views[index - 1] is LifeFormRow), last: !(next is LifeFormRow))
            setCustomSpacing(next is LifeFormRow ? 0 : UIStackView.spacingUseDefault, after: row)
        }
    }

    /// 在两组行之间留出间隔。
    func breakRows() {
        let gap = UIView()
        gap.heightAnchor.constraint(equalToConstant: 0).isActive = true
        addArrangedSubview(gap)
    }
}

/// 居中的大字金额输入，点开就是数字键盘。
final class LifeAmountHead: UIView {
    init(_ field: UITextField) {
        super.init(frame: .zero)
        let mark = UILabel()
        mark.text = "¥"
        mark.font = .amount(26, .title2, weight: .medium)
        mark.adjustsFontForContentSizeCategory = true
        mark.textColor = .secondaryLabel
        field.borderStyle = .none
        field.font = .amount(46, .largeTitle)
        field.adjustsFontForContentSizeCategory = true
        field.adjustsFontSizeToFitWidth = true
        field.minimumFontSize = 24
        field.textAlignment = .natural
        field.placeholder = "0.00"
        field.accessibilityLabel = "金额（元）"
        // 文本框没有可用的基线，符号按大字的视觉中线略微下移。
        mark.transform = CGAffineTransform(translationX: 0, y: 5)
        let row = UIStackView(arrangedSubviews: [mark, field])
        row.alignment = .center
        row.spacing = 6
        row.translatesAutoresizingMaskIntoConstraints = false
        addSubview(row)
        NSLayoutConstraint.activate([
            row.centerXAnchor.constraint(equalTo: centerXAnchor), row.topAnchor.constraint(equalTo: topAnchor, constant: 2),
            row.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -6),
            row.leadingAnchor.constraint(greaterThanOrEqualTo: leadingAnchor), field.widthAnchor.constraint(greaterThanOrEqualToConstant: 90)
        ])
        addGestureRecognizer(UITapGestureRecognizer(target: field, action: #selector(becomeFirstResponder)))
    }
    required init?(coder: NSCoder) { nil }
}
