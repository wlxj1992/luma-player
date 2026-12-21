# Luma 的 Windows 网络接口补丁

上游为 [librqbit-dualstack-sockets 0.7.0](https://github.com/ikatson/librqbit-dualstack-sockets/tree/e2f221ca745c25c7790abb593ed260ce5a499fa1)。原始 crates.io 压缩包的 SHA-256 为 `f7189f1ff66ca75055137a38b062ba7df9691d071b7172e5090997c62eb4b4de`。上游版权声明见 [LICENSE](LICENSE)，许可全文见 [LICENSE-APACHE](LICENSE-APACHE)。

- `Cargo.toml` 使用上游原始清单，并为 Windows 直接声明 WinSock 依赖。
- `src/bind_device.rs` 接受非零十进制网络接口索引，在指定接口的连接上设置 WinSock 单播出口。IPv4 采用网络字节序，IPv6 采用主机字节序。
- `src/socket.rs` 为双栈 UDP 套接字同时设置 IPv4 和 IPv6 出口。若无法同时设置，尝试在同一接口创建仅支持 IPv4 的套接字。指定接口不可用时向调用方返回错误。

该补丁仅在 Windows 调用方显式传入接口索引时启用。它只作用于本库创建的套接字，系统路由、主机名解析和其他程序的网络配置均维持原样。
