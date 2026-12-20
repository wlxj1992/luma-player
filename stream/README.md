# Luma Stream

Luma 打开磁力链接时才会启动 `luma-stream.exe`。本地视频播放无需加载 BitTorrent 引擎。

## 构建与验证

在本目录执行以下命令。目标环境为 Windows x64、Rust 2024 和 MSVC。

```powershell
cargo test --locked
cargo build --release --locked
```

把 `target/release/luma-stream.exe` 放在 `Luma.exe` 旁边。发布时请附带 [依赖许可说明](THIRD_PARTY.txt)。

默认测试在本机创建两个隔离的 BitTorrent 节点，验证元数据交换、分段读取、换集和缓存清理，不依赖公网资源。若将环境变量 `LUMA_TEST_MP4` 指向一个小型 MP4（至少 100 KB、时长超过 2 秒），同时将 `LUMA_TEST_FFMPEG` 指向 FFmpeg 可执行文件，还会通过本机 HTTP 服务跳转到第 1 秒并解码一帧。

## 与主程序通信

主程序为会话创建独立临时工作目录，从标准输入写入一行 UTF-8 磁力链接，并持续读取标准输出的逐行 JSON。写入下一行 `stop` 或关闭输入即可取消。进程结束后由主程序清理目录。

- `loading` 表示正在发现节点，`message` 为中文状态。
- `ready` 的 `files` 数组包含文件名 `name`、字节数 `size` 和本次会话的 `url`。每个 URL 使用单独的随机路径，仅在 `127.0.0.1` 的临时端口提供 GET、HEAD 和单段 HTTP Range 请求。播放时请让本机地址绕过代理。
- `progress` 每约 700 毫秒报告活动节点数 `peers`、当前文件已缓存字节数 `bytes`、总字节数 `total` 及下载速度 `speed`（字节/秒）。
- `error` 的 `message` 可直接显示给用户。

## 兼容性与隐私

支持含 BTIH 的 v1 和混合磁力链接。通过 DHT 和链接中至多 12 个公网 IPv4 UDP Tracker 寻找节点。忽略 HTTP Tracker、网页种子与指定对端，不支持仅含 BTMH 的 v2 链接。获取元数据最多等待 150 秒。实际起播时间取决于节点可用性和带宽。

首次 GET 选择要下载的文件，拖动时优先读取目标位置附近的分块。换集会改变下载选择，已缓存的分块保留到本次进程结束。缓存以 64 KiB 页写入关闭即删除的临时文件，文件名不来自种子。长时间播放可能缓存完整视频，请预留相应磁盘空间。

组件关闭了会话和 DHT 持久化、局域网发现以及视频分块上传。磁力播放会直接连接其他节点，节点可能看到本机公网 IP 和资源标识。清理本机缓存无法消除网络侧记录。
