<img src="resources/icon.svg" width="86" height="86" align="right" alt="Snaploom 图标">

# Snaploom

一款用 Rust 编写的 macOS 菜单栏截图工具。按 **⌃⌥A**，单击窗口或拖出选区，就能标注、贴图、提取文字、截长图或录制 GIF。截图和识别都在本机完成。

**0.1.8** · macOS 14 及以上 · Apple 芯片与 Intel

[使用指南](docs/usage.md) · [构建与签名](docs/building.md) · [性能测试](PERFORMANCE.md) · [第三方许可](THIRD-PARTY.txt)

## 第一次使用

1. 打开已有的 DMG，将 `Snaploom.app` 拖到「应用程序」并启动。只有源码时，先看下方的[开发与打包](#开发与打包)。
2. 按 **Control + Option + A**。首次使用时，在「系统设置 → 隐私与安全性 → 屏幕录制」中允许 Snaploom，按系统提示重启应用。
3. 单击蓝框选择整个窗口，或按住鼠标拖动框选。拖动任意一条边可以缩放，拖动内部可以移动。按 **回车** 复制，按 **⌘S** 保存并复制，按 **Esc** 取消。

默认保存到 `~/Pictures/Snaploom`。菜单栏的「设置」可修改唯一的全局快捷键、隐藏图标或开启登录时自动启动。隐藏图标后，从「应用程序」再次打开 Snaploom 可进入设置。

## 选区工具

| 要做什么 | 怎么用 |
| --- | --- |
| 标注或遮盖 | 选择图形、箭头、画笔、文字、马赛克、高亮或水印。点击工具可调颜色、粗细或透明度 |
| 固定到屏幕 | 点保存按钮左侧的大头针。直接拖动，滚轮缩放，双击关闭 |
| 提取文字 | 点文字扫描图标，用系统 Vision 本地识别。编辑后按 ⌘C 复制选中文字，或按 ⌘↩ 复制全文 |
| 识别二维码 | 复制识别结果，确认域名后可用默认浏览器打开网页 |
| 拼接长图 | 点长图按钮，向下滚动并查看侧边预览。自动滚动需要辅助功能权限，手动滚动无需该权限 |
| 录制 GIF | 点录制按钮。长图和 GIF 点「完成」都会保存并复制，也可以点「另存为…」选择目录 |

长图和 GIF 会采集选区内的实时画面。录制前请确认范围内没有敏感内容。部分应用粘贴 GIF 时只显示第一帧，可以直接发送保存的 GIF 文件。

## 开发与打包

在 Mac 上准备 Rust 1.89 或更高版本，以及带 macOS 14 或更新 SDK 的 Xcode 命令行工具。在项目根目录运行下列命令即可测试与编译，无需个人签名私钥。

```sh
cargo test --locked --lib --test recording --test qr
cargo build --locked --release --bin snaploom
```

发布安装包需要登录钥匙串中的原签名身份。仓库仅保存公开证书指纹。自签名版本未经 Apple 公证，丢失原私钥后无法用同一身份发布更新。

```sh
# 按当前 Mac 架构生成 DMG
bash build.command

# 或者同时支持 Apple 芯片和 Intel
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash build.command --universal
```

输出位于 `dist/`。在 Linux 上复现双架构打包、检查签名或从备份恢复项目，请参阅[构建与签名](docs/building.md)。

## 源码导航

| 目录或文件 | 内容 |
| --- | --- |
| [src/mac/](src/mac/) | ScreenCaptureKit 采集、热键、系统权限、登录项、剪贴板与文件输出 |
| [src/mac/ui/](src/mac/ui/) | 框选、标注、工具栏、识别结果和录制控制 |
| [src/scroll.rs](src/scroll.rs) · [src/auto_scroll.rs](src/auto_scroll.rs) | 滚动匹配、条带拼接、预览采样和自动滚动节奏 |
| [src/animation.rs](src/animation.rs) · [src/lib.rs](src/lib.rs) | GIF 差异帧编码和共享图像处理 |
| [tests/](tests/) · [examples/](examples/) | 集成测试、识别样例和性能测试程序 |
| [resources/](resources/) · [build.command](build.command) | 应用元数据、图标、安装说明与 macOS 打包入口 |
| [packaging/linux/](packaging/linux/) · [signing/](signing/) | Linux 交叉编译、磁盘映像制作、签名及升级检查 |
