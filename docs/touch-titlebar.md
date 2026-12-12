# 触屏与自定义标题栏

标题栏的外观和交互控件由 Vue 绘制。拖动窗口时，优先让系统从落指开始管理整次拖动。**移动窗口坐标不等于启动系统拖动**：逐帧设置位置无法替代系统的屏幕边缘平铺，也容易在快速纵向滑出标题栏时丢失事件。

## macOS：空白区使用原生手势

1. `TitleTabs.vue` 观察标签轨道和可用宽度。`src/lib/titlebar-touch-region.ts` 只取轨道右侧到工具按钮左侧的空白矩形。各尺寸除以 WebView 宽度后传递，Swift 按实际宽度换算为 pt。标签溢出、区域无效或组件卸载时移除覆盖层，不能遮住标签、更多按钮和交通灯。
2. `src-tauri/src/commands/window.rs` 的 `sync_titlebar_touch_region` 只处理主窗口。检测到 macOS 27 及以上、且有支持触摸的显示器时，在主线程安装透明的 `TitlebarHost`。SwiftUI 的 `WindowDragGesture` 本身需要 macOS 15 及以上；不要把 API 可用版本和触摸能力检测混为一谈。
3. `src-tauri/src/commands/titlebar_touch.swift` 复用同一个宿主视图。窗口未激活时，它必须自己接受首次点击，不能依赖 WKWebView 的 `acceptsFirstMouse:`。双击使用独立的 `NSClickGestureRecognizer`，允许与拖动同时识别，不延迟主键事件。不要让拖动等待第二次点击。
4. 双击由 `zoom_frame` 记录并恢复普通窗口尺寸和位置，放大使用当前屏幕的可用区域，不进入独立全屏空间。`TitleBar.vue` 不再执行第二次切换。系统平铺预览受系统设置、屏幕布局和窗口最小尺寸限制。

`src-tauri/build.rs` 仅在 macOS 构建中调用 `xcrun swiftc`，需要带 macOS 15 或更高 SDK 的 Xcode。Swift 静态库按 Rust 目标架构编译。修改 Swift、Rust 或权限后请重新启动 `pnpm start`，仅刷新页面不足以验证原生改动。

## WebView 回退与 Windows

- macOS 未被原生层接收的区域保留 `src/lib/touch-input.ts`。在实测设备上，WKWebView 可将手指报告为 `mouse`，并从 `pointermove` 经 `pointercancel` 移交给 `wheel`。移交后使用屏幕坐标差，不累计窗口自身移动也会影响的滚轮增量。不要对整个标题栏设置 `touch-action: none` 或强制捕获指针。回退定位权限仅授予 macOS 主窗口。
- Windows 由 `lib.rs::merge_webview2_browser_args` 合并 `msWebView2EnableDraggableRegions`，并保留已有 WebGPU 等参数。`app-drag-region` 标记空白区；其后代中的交互容器必须使用 `app-no-drag`。同时保留 Tauri 的 `data-tauri-drag-region`。Windows 和 Linux 都不调用 Swift 命令或安装 JS 窗口定位驱动。
- 在内容区域，`data-pointer="touch"` 使原本仅悬停可见的操作常驻。只在排序手柄、分隔条等局部使用 `touch-none`，并处理 `pointercancel`，避免手势取消后仍然调整大小。

## 回归清单

- **macOS 触屏**：从其他应用切回时直接拖动；连续快速上下、左右及斜向拖动；经过顶部菜单栏再返回；检查边缘平铺预览，双击放大和还原，再从放大状态拖出。不能出现坐标偏移、闪烁或双击切换两次。
- **Windows**：分别用鼠标、手指和触笔验证拖动、贴靠、双击、窗口控制按钮；检查主窗口和托盘弹窗均能启动。交叉编译不能代替 WebView2 真机验证。
- **两端**：在不同界面缩放比例下增删标签直至溢出，再关闭至出现空白区。验证首页、标签排序、关闭、更多和设置按钮；验证终端与 Git 分隔条可拖动且取消后停止。
- **自动化**：前端执行 `pnpm lint`、`pnpm format:check`、`pnpm test:unit`、`pnpm build`。在 `src-tauri` 下执行 `cargo test --locked --lib webview2_args`，macOS 完整串行测试采用 `.github/workflows/quality.yml` 中的跳过清单。
