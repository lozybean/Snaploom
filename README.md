<img src="resources/icon.svg" width="86" height="86" align="right" alt="Snaploom 图标">

# Snaploom

一款用 Rust 编写的 macOS 菜单栏截图与录屏工具。按 **⌃⌥A**，单击窗口或拖出选区，就能标注、贴图、提取文字、截长图、录制 GIF 或带声音的 MP4 视频。画面和音频都在本机处理。

**0.2.1** · macOS 14 及以上 · Apple 芯片与 Intel

[使用指南](docs/usage.md) · [构建与签名](docs/building.md) · [性能测试](PERFORMANCE.md) · [第三方许可](THIRD-PARTY.txt)

## 第一次使用

1. 打开已有的 DMG，将 `Snaploom.app` 拖到「应用程序」并启动。只有源码时，先看下方的[开发与打包](#开发与打包)。
2. 按 **Control + Option + A**。首次使用时，在「系统设置 → 隐私与安全性 → 屏幕录制」中允许 Snaploom，按系统提示重启应用。
3. 单击蓝框选择整个窗口，或按住鼠标拖动框选。拖动任意一条边可以缩放，拖动内部可以移动。点绿色对勾或按 **回车** 复制，点下载按钮或按 **⌘S** 另存为 PNG，按 **Esc** 取消截图。

截图另存时可选择文件名和位置，默认打开「下载」。取消另存会回到原选区，保留标注。保存和取消都不会改写剪贴板。

菜单栏的「设置」可修改唯一的全局快捷键、隐藏图标或开启登录时自动启动。隐藏图标后，从「应用程序」再次打开 Snaploom 可进入设置。

## 选区工具

| 要做什么 | 怎么用 |
| --- | --- |
| 标注或遮盖 | 选择图形、箭头、画笔、文字、马赛克、高亮或水印。点击工具可调颜色、粗细或透明度 |
| 固定到屏幕 | 点下载按钮左侧的大头针。直接拖动，滚轮缩放，双击关闭 |
| 提取文字 | 点文字扫描图标，用系统 Vision 本地识别。编辑后按 ⌘C 复制选中文字，或按 ⌘↩ 复制全文 |
| 识别二维码 | 复制识别结果，确认域名后可用默认浏览器打开网页 |
| 拼接长图 | 点长图按钮，向下滚动并查看侧边预览。自动滚动需要辅助功能权限，手动滚动无需该权限 |
| 录制 GIF | 点带三角形的播放图标，直接录制无声 GIF |
| 录制视频 | 点 GIF 右侧带红点的摄像机，在二级菜单中设置分辨率、帧率、系统声音、麦克风和鼠标，点「开始录制」。可暂停和继续 |

长图、GIF 和 MP4 采集选区内的实时画面。点「完成」保存到 `~/Pictures/Snaploom` 并复制，或点「另存为…」选择目录。视频默认最高 1080p、30 fps，开启系统声音和鼠标，关闭麦克风。系统声音可能包含选区外其他应用的声音。部分应用粘贴 GIF 时只显示第一帧，可以直接发送保存的 GIF 文件。

## 开发与打包

在 Mac 上准备 Rust 1.89 或更高版本，以及带 macOS 14 或更新 SDK 的 Xcode 命令行工具。在项目根目录运行下列命令即可测试与编译，无需个人签名私钥。

```sh
cargo test --locked --lib --test recording --test qr
cargo build --locked --release --bin snaploom
```

自 0.2.0 起，发布包固定使用登录钥匙串中的 `Snaploom Local Code Signing` 身份。由旧版或临时测试版切换时可能需要重新授权一次。仓库仅保存公开证书指纹，请单独备份签名身份。自签名版本未经 Apple 公证。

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
| [src/mac/video/](src/mac/video/) · [src/mac/video.rs](src/mac/video.rs) | MP4 写入、麦克风采集、音频混合、时间同步和录屏设置 |
| [src/mac/ui/](src/mac/ui/) | 框选、标注、工具栏、识别结果和录制控制 |
| [src/scroll.rs](src/scroll.rs) · [src/auto_scroll.rs](src/auto_scroll.rs) | 滚动匹配、条带拼接、预览采样和自动滚动节奏 |
| [src/animation.rs](src/animation.rs) · [src/lib.rs](src/lib.rs) | GIF 差异帧编码和共享图像处理 |
| [tests/](tests/) · [examples/](examples/) | 集成测试、识别样例和性能测试程序 |
| [resources/](resources/) · [build.command](build.command) | 应用元数据、图标、安装说明与 macOS 打包入口 |
| [packaging/linux/](packaging/linux/) · [signing/](signing/) | Linux 交叉编译、磁盘映像制作、签名及升级检查 |
