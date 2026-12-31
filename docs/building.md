# 构建、签名与恢复

[返回项目首页](../README.md) · [使用指南](usage.md)

## 选择构建方式

| 目标 | 入口 | 需要原签名身份 |
| --- | --- | --- |
| 验证源码和测试 | `cargo test --locked --lib --test recording --test qr` | 否 |
| 在 Mac 上编译命令行可执行文件 | `cargo build --locked --release --bin snaploom` | 否 |
| 在 Mac 上制作当前架构的安装包 | [build.command](../build.command) | 是 |
| 在 Mac 上制作双架构安装包 | `bash build.command --universal` | 是 |
| 在 Linux 上交叉编译两种架构 | [cross-build.sh](../packaging/linux/cross-build.sh) | 否 |
| 在 Linux 上制作并验证双架构安装包 | [package.sh](../packaging/linux/package.sh) | 是 |

下文的命令都从项目根目录执行。应用只在 macOS 14 或更高版本运行。构建机第一次下载依赖时需要联网。

## 在 Mac 上开发

准备 Rust 1.89 或更高版本和带 macOS 14 或更高版本 SDK 的 Xcode 命令行工具。可用 `xcode-select --install` 安装命令行工具，Rust 安装方法见 [rustup.rs](https://rustup.rs/)。

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --lib --test recording --test qr
cargo build --locked --release --bin snaploom
```

可执行文件在 `target/release/snaploom`。跨平台测试覆盖图像处理、拼接、自动滚动节奏、识别结果处理、GIF 和输出流程。图形会话中的 Mac 还可以运行 `cargo test --locked --bin snaploom`，检查 Vision、窗口选择、光标命中区域、工具栏顺序、剪贴板和 MP4 导出。视频测试使用合成帧和音频样本，无需真实录屏或麦克风授权。性能测试见[性能审查](../PERFORMANCE.md)。

实机验证麦克风时，从带有 [Info.plist](../resources/Info.plist) 和 [音频输入授权](../resources/Snaploom.entitlements) 的应用包启动。直接运行开发目录中的二进制文件时，请在录屏菜单关闭麦克风。正式打包脚本会为启用强化运行时的应用加入音频输入授权。

## 保留升级签名

应用标识固定为 `local.snaploom.capture`。从 0.2.0 开始，所有架构和版本都复用 `Snaploom Local Code Signing` 证书及对应私钥。仓库中 [signing/](../signing/) 保存了签名与验证程序、证书 SHA-1 标识和 SHA-256 指纹。证书标识用于 macOS 的指定要求，SHA-256 指纹用于核对实际签名人。常规发版仅更新版本号，保留这两个指纹。

日常在 Mac 上打包直接使用登录钥匙串中的签名身份，无需在磁盘上创建口令文件。请将加密备份放在项目目录外，口令单独保管。

**请在归档开发环境前单独备份签名身份。** 把加密的 `Snaploom-Personal.p12` 保存在受保护的离线位置，把口令另存到密码管理器。两者都不能提交到 Git。Git 备份、证书指纹和安装包都无法恢复签名私钥。仅安装和使用应用无需私钥。

签名脚本找不到原身份或指纹不匹配时会停止。换用新证书后，macOS 可能要求重新授权。自签名安装包未经 Apple 公证，正常升级也可能遇到系统的周期性授权提醒。

### 在 Mac 上打包

换机时，在「钥匙串访问」中把加密的 `Snaploom-Personal.p12` 导入登录钥匙串。确认身份包含私钥，且下列检查能找到仓库固定的证书。只导入公开的 `.cer` 文件无法签名。

```sh
security find-identity -p codesigning | grep -F "$(cat signing/certificate.sha1)"
```

在项目目录按需执行以下打包命令。

```sh
# 只打包当前架构
bash build.command

# 同时支持 Apple 芯片和 Intel
rustup target add aarch64-apple-darwin x86_64-apple-darwin
bash build.command --universal
```

脚本依次执行测试、编译、组装应用、签名、核验证书和创建磁盘映像。双架构模式用 Xcode 的 `lipo` 合并并核对两份可执行文件。输出为 `dist/Snaploom-<版本>-macOS-<架构>.dmg`，架构为 `arm64`、`x86_64` 或 `universal`。

### 在 Linux 上交叉编译和打包

以下是 0.2.1 双架构安装包的构建流程。使用 x86_64 Linux、Rust 1.91.1（GNU 工具链）、C 编译器、Python 3.10 以上及 venv。所需 Rust 依赖由两份 `Cargo.lock` 固定，制作磁盘映像的 Rust 工具独立编译，不会链接到应用中。

```sh
rustup toolchain install 1.91.1 --profile minimal
export RUSTUP_TOOLCHAIN=1.91.1
rustup target add aarch64-apple-darwin x86_64-apple-darwin
python3 -m venv .venv
source .venv/bin/activate
python3 -m pip install -r packaging/linux/requirements.txt
bash packaging/linux/cross-build.sh
```

两个可执行文件位于 `target/<目标架构>/release/snaploom`。Linux 脚本使用 Rust 工具链中的 `ld64.lld`、Zig 提供的 `libSystem.tbd` 和从目标文件生成的临时框架声明。它依赖当前的单编译单元和 LTO 配置。Linux 环境没有 Apple 的 `xcrun`，构建时可能出现 SDK 探测警告。新增系统 API 后需用 Mac 的真实 SDK 核实可用性。

制作签名 DMG 还需要 OpenSSL 3、[rcodesign 0.29.0](https://github.com/indygreg/apple-platform-rs) 和支持 LZFSE 的 [7-Zip](https://www.7-zip.org/) 命令 `7zz`。若工具不在 PATH 中，可设置 `RCODESIGN` 和 `SEVENZIP` 指向对应可执行文件的绝对路径。将原有 `Snaploom-Personal.p12` 和口令文件 `password.txt` 放在项目外的受限目录中，目录权限为 700，文件权限为 600。

```sh
bash packaging/linux/package.sh "$HOME/.snaploom-signing"
```

该命令包含交叉编译步骤。脚本会合并两个架构，签名应用和 DMG，检查映像及证书，解包比对文件，再在副本上模拟签名升级。检查通过后才写入 `dist/Snaploom-<版本>-macOS.dmg`。可在不提供私钥的情况下复核 Linux 流程生成的映像。

```sh
python3 packaging/linux/verify_dmg.py dist/Snaploom-0.2.1-macOS.dmg
```

已有单独组装好的应用时，可直接调用以下命令。第一条会签名指定的应用，第二条用临时副本模拟升级并测试缺少密钥、标识错误等情况。

```sh
python3 signing/sign.py dist/Snaploom.app --identity-dir "$HOME/.snaploom-signing"
python3 signing/test_upgrade.py dist/Snaploom.app --identity-dir "$HOME/.snaploom-signing"
```

## 本地 Git 备份与恢复

先用 `git status` 确认要保留的改动均已提交。下列命令会把本地分支和标签连同历史导出到项目目录外，也可以只导出当前提交的源码。

```sh
git bundle create ../Snaploom.bundle HEAD --branches --tags
git bundle verify ../Snaploom.bundle
git archive --format=zip --prefix=Snaploom/ --output=../Snaploom-Source.zip HEAD
```

将备份文件下载到工作区以外的安全位置。在另一台电脑上，进入备份文件所在目录执行以下命令。若文件名带版本号，请按实际名称替换。

```sh
git clone Snaploom.bundle Snaploom
cd Snaploom
git fsck --full
git log -1 --oneline
git tag --list
```

从 bundle 克隆后，`origin` 默认指向本地备份文件。接入远程仓库时需更新该地址。ZIP 只包含当前提交的文件。两种备份都不包含已忽略的安装包、构建缓存或签名私钥。需要离线重装时请另存最新 DMG。
