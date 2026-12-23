# <img src="assets/luma.png" width="40" height="40" align="center" alt=""> Luma

轻量的 Windows x64 视频播放器。用 Rust 编写，采用 Win32、Direct2D 和 DirectWrite 绘制界面，视频由 libmpv 播放。移动鼠标即可调出控制栏。

[下载 Windows 版](https://github.com/wlxj1992/luma-player/releases/latest) · [首次启动与离线安装](setup/README.md) · [磁力播放说明](stream/README.md)

![Luma 主界面，左侧提供打开视频和磁力链接两个入口，右侧是浅蓝色动态背景](assets/home.jpg)

## 开始播放

1. 在 Releases 下载 `Luma-2.0.2-windows-x64.zip`，解压整个文件夹到可写位置。可用 PowerShell 的 `Get-FileHash` 对照同一页面的 `SHA256SUMS.txt`。当前版本未做 Windows 代码签名。
2. 双击 `Luma.exe`。首次启动若缺少播放引擎，确认后会从 GitHub 下载约 31 MiB 的固定版本压缩包，分别校验压缩包和解出的 DLL。也可按[离线说明](setup/README.md)提前放入压缩包。
3. 拖入视频或目录，或按 `Ctrl + O` 选片。要从文件管理器直接启动 Luma，可右击某类视频，在“打开方式”里选中 `Luma.exe` 并设为该类型的默认程序。

下载包约 2.6 MiB，包含播放器、磁力组件和引擎安装工具。安装播放引擎后约占 124 MiB，不含播放中的临时缓存。本地视频可离线播放。自动下载使用 Windows 自带的 `curl.exe`。

## 播放体验

- 支持 MP4、MKV、MOV、AVI、WebM、FLV、M2TS 等常见容器。自动选择可用的硬件解码，具体支持取决于片源、解码库与显卡驱动。
- 打开文件后，在后台扫描同目录视频，并按文件名自然排序。双击另一段视频会复用当前播放器窗口。
- 支持全屏、正反向旋转、倍速、字幕和音轨切换。时间预览独立绘制，进度条有 32 个逻辑像素高的点击区域。
- 首页背景由程序实时绘制，播放期间停止首页动画。右上角 × 直接退出。
- 磁力组件仅在需要时启动。支持含 BTIH 的 v1 与混合磁力链接，支持多文件选择和按需定位。暂不支持仅含 BTMH 的纯 v2 链接。启动速度取决于节点与带宽。

## 磁力连接

按 `Ctrl + M` 粘贴链接，默认沿用系统网络。若 DHT 一直没有响应，可点“连接选项”，勾选“仅本次磁力播放直连”再开始播放。直连会为本次 BT 通信选择物理网卡，对端可能看到真实出口 IP。无需关闭其他应用，下一次打开链接时直连默认关闭。

加载时可查看 DHT 节点、连接尝试和累计连通次数。拿到文件列表后可直接选集，界面显示传输节点、完整种子和速度。播放中移动鼠标即可查看统计。节点数量无法保证所需片段可用。若超时，界面会说明在哪一步遇到了问题。“重试”沿用本次链接、选集和连接方式，重新建立连接并缓冲。

## 快捷键

| 操作 | 按键 |
| --- | --- |
| 打开视频、磁力链接 | Ctrl + O、Ctrl + M |
| 粘贴路径或链接 | Ctrl + V |
| 播放与暂停 | 空格 |
| 全屏切换 | 双击画面、F、F11 或回车 |
| 收起列表或退出全屏 | Esc |
| 顺时针、逆时针旋转 90° | R、Shift + R |
| 旋转复位 | 0 |
| 快退、快进 | ← / → 每次 5 秒，按住 Ctrl 每次 30 秒 |
| 音量、静音 | ↑ / ↓ 或滚轮、M |
| 显示或收起播放列表 | L |
| 上一集、下一集 | Page Up、Page Down |
| 切换字幕、音轨 | S、A |
| 返回首页、退出程序 | Ctrl + W、Alt + F4 |
| 快捷键帮助 | F1 |

## 本地数据

播放器只在当前用户的 `HKCU\Software\Luma\Player` 下保存音量。播放列表和播放进度随会话结束而清除。切换片源、返回首页或退出时清理本次磁力缓存，异常中断后会在下次启动重试。Windows、文件管理器和其他程序可能独立保留记录。

磁力播放会连接其他节点，对方可能看到公网 IP 和资源标识。组件关闭了视频分块上传和会话持久化。若系统无法返回可用的 DHT 入口 IPv4 地址，会向 Google 公共 DNS 查询内置的入口域名，不提交资源标识。请仅播放有权访问的内容，详见[连接与缓存说明](stream/README.md)。

## 性能实测

在一台 Windows 10 x64 电脑上使用已安装播放引擎的 2.0.0 发布版。每次启动独立进程，用窗口内容识别首页按钮或样片首帧，分别测量 5 次。未清空系统文件缓存。视频样片为本地无声 MP4，使用 D3D11VA 硬件解码。

| 测量项目 | 中位数 | 最短至最长 |
| --- | ---: | ---: |
| 启动至首页可见 | 159 ms | 145–168 ms |
| 打开 1080p H.264 至首帧可见 | 697 ms | 661–728 ms |
| 打开 4K HEVC 至首帧可见 | 731 ms | 708–746 ms |

计时从启动进程开始。首次下载、文件管理器调度和网络缓冲不计入上述结果。不同硬件和片源的表现会有差异。

## 从源码构建

需要 Windows x64、Rust stable MSVC、Visual Studio C++ 构建工具、Windows SDK 和 PowerShell 7。三个 Cargo 工程使用独立锁文件。

```powershell
cargo test --locked
cargo test --locked --manifest-path setup/Cargo.toml
cargo test --locked --manifest-path stream/Cargo.toml
pwsh -File ./scripts/package.ps1
```

发布 ZIP 和校验文件会写入 `dist/`。主程序在 `src/`，安装工具在 `setup/`，磁力组件在 `stream/`。若只调试主程序，请将 `libmpv-2.dll` 放在主程序旁边，并按需加入两个辅助程序。

## 许可与致谢

Luma 自有代码使用 [MIT 许可](LICENSE)。[应用图标](assets/luma.ico)包含 16 至 256 像素的九档尺寸，已嵌入主程序。播放控制和菜单使用 [Lucide](https://lucide.dev/) 图标，详见[图标许可](icons/LICENSE)。

[Rust 主程序](THIRD_PARTY.txt)、[首次安装工具](setup/THIRD_PARTY.txt)和[磁力组件](stream/THIRD_PARTY.txt)分别列出依赖许可。[mpv](https://mpv.io/installation/) 播放引擎由用户单独获取，适用上游许可，构建版本及源代码链接见[引擎说明](setup/README.md)。
