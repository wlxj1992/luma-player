# Luma 播放引擎安装工具

`luma-setup.exe` 是 Windows x64 的独立组件。请将它和 `Luma.exe` 放在同一个可写目录。主程序在初次启动缺少播放引擎时征得用户同意，然后在后台无参数运行此工具。工具不显示窗口。退出码 `0` 表示播放引擎已通过校验，`1` 表示安装失败。

## 在线与离线安装

在线安装使用 Windows 系统目录中的 `curl.exe`，通过 HTTPS 获取 [shinchiro 提供的固定版本压缩包](https://github.com/shinchiro/mpv-winbuild-cmake/releases/download/20261210/mpv-dev-x86_64-20261210-git-afd386480c.7z)。如直链下载失败，工具会重试一次，再通过 GitHub 发行资产 API 请求同一文件。每次请求最长 100 秒。

离线安装时，把 `mpv-dev-x86_64-20261210-git-afd386480c.7z` 原样放在两个 EXE 旁边，启动 Luma 即可。只要存在这个文件，工具就不会联网。若文件损坏，请重新获取压缩包，或移走它再使用在线安装。

工具先校验压缩包，再将根目录的 `libmpv-2.dll` 解压至临时文件。第二次校验通过后，在同一目录原子重命名。已有 DLL 只做校验，任何情况都不会覆盖。线上下载的压缩包只存于内存。安装过程无需单独安装 7-Zip。

| 文件 | 字节数 | SHA-256 |
| --- | ---: | --- |
| 上游压缩包 | 32,156,873 | `9f7cb0c52e4e1297aa5ab2e33fe59273b81646a8d93b9361042d8d4c875d3af5` |
| libmpv-2.dll | 123,267,584 | `0cdea144d82472c0fa7b74e6184d30cbea123d2bcad9f4f8dec9bded4fccb62a` |

## 构建与测试

在本目录使用 Rust 的 Windows x64 MSVC 工具链和 Windows SDK 构建。独立工程的产物位于 `target\release\luma-setup.exe`。

```powershell
cargo build --locked --release
cargo test --locked --release --test bootstrap
```

若本目录有上述压缩包，可运行包含并发安装的完整离线测试。

```powershell
$env:LUMA_TEST_ARCHIVE = (Resolve-Path -LiteralPath '.\mpv-dev-x86_64-20261210-git-afd386480c.7z').Path
cargo test --locked --release --test bootstrap -- --include-ignored
```

安装工具的依赖许可见 [THIRD_PARTY.txt](THIRD_PARTY.txt)。播放引擎的源码与许可说明见 [mpv](https://github.com/mpv-player/mpv/tree/afd386480c)、[FFmpeg](https://github.com/FFmpeg/FFmpeg/tree/a08586ab6) 和 [上游构建工程](https://github.com/shinchiro/mpv-winbuild-cmake/tree/20261210)。
