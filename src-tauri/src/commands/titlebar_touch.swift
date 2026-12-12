import AppKit
import SwiftUI

// 不用 DragGesture.onChanged 逐帧 setFrame：交由系统维护拖动会话和边缘平铺。
@available(macOS 15, *)
private struct WindowHandle: View {
    var body: some View {
        Color.clear
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .contentShape(Rectangle())
            .gesture(WindowDragGesture())
            .accessibilityHidden(true)
    }
}

// 原生层是独立的命中目标，WKWebView 的 acceptsFirstMouse 不会传给它。
@available(macOS 15, *)
private final class TitlebarHost: NSHostingView<WindowHandle>, NSGestureRecognizerDelegate {
    var toggle: (() -> Void)?

    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    func installDoubleClick() {
        let click = NSClickGestureRecognizer(target: self, action: #selector(doubleClick(_:)))
        click.numberOfClicksRequired = 2
        click.allowedTouchTypes = .direct
        click.delaysPrimaryMouseButtonEvents = false
        click.delegate = self
        addGestureRecognizer(click)
    }

    // 不要求系统拖动先等待第二次点击，也不让双击阻断已经开始的拖动。
    func gestureRecognizer(_ gestureRecognizer: NSGestureRecognizer,
                           shouldRecognizeSimultaneouslyWith other: NSGestureRecognizer) -> Bool {
        true
    }

    @objc private func doubleClick(_ click: NSClickGestureRecognizer) {
        if click.state == .ended { toggle?() }
    }
}

@MainActor private var regionKey: UInt8 = 0

// Rust 只在主线程同步标题栏几何，实际拖动不经过 IPC。
@MainActor @_cdecl("rm_titlebar_region")
public func updateTitlebar(_ ptr: UnsafeMutableRawPointer, _ left: Double, _ right: Double,
                           _ height: Double, _ zoom: @escaping @convention(c) (UnsafeMutableRawPointer, Bool) -> Void) {
    guard #available(macOS 15, *) else { return }
    let web = Unmanaged<NSView>.fromOpaque(ptr).takeUnretainedValue()
    let old = objc_getAssociatedObject(web, &regionKey) as? TitlebarHost
    guard right > left, height > 0, let window = web.window else {
        old?.removeFromSuperview()
        objc_setAssociatedObject(web, &regionKey, nil, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        return
    }
    // 位于 WebKit 之外，避免滚动识别器与直接触摸竞争。没有内容容器时才挂入 WebView。
    let parent = window.contentView ?? web
    let host = old ?? TitlebarHost(rootView: WindowHandle())
    if old == nil {
        host.sizingOptions = []
        host.safeAreaRegions = []
        host.toggle = { [weak window] in
            guard let window else { return }
            zoom(Unmanaged.passUnretained(window).toOpaque(), false)
        }
        host.installDoubleClick()
        objc_setAssociatedObject(web, &regionKey, host, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }
    let bounds = web.bounds
    let h = min(height * bounds.width, 100)
    let rect = NSRect(x: bounds.minX + left * bounds.width,
                      y: web.isFlipped ? bounds.minY : bounds.maxY - h,
                      width: (right - left) * bounds.width, height: h)
    let frame = parent.convert(rect, from: web)
    if host.frame != frame { host.frame = frame }
    if host.superview !== parent {
        host.removeFromSuperview()
        parent.addSubview(host, positioned: .above, relativeTo: nil)
    }
}
