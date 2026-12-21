# Luma 的 DHT 补丁

本目录来自 [librqbit-dht 9.1.0](https://github.com/ikatson/rqbit/tree/4309d38769ef93f6ee4f01a1ab147009a197fa8f/crates/dht) 的 crates.io 源码包。上游版权声明见 [LICENSE](LICENSE)，许可全文见 [LICENSE-APACHE](LICENSE-APACHE)。

Luma 修改了 `src/dht.rs`。

- 保留 DHT 节点发现和资源查询，关闭由 µTP 监听端口触发的 `announce_peer`。
- 在尝试连接返回的节点和对端之前，过滤零端口、局域网、回环、保留和常见合成地址。
- 路由表建立初期提前进行前两次补查，之后恢复常规查询间隔。对失败或曾返回对端的节点设定 20 秒重复请求间隔。
- 通过 `responsive_nodes` 统计上游路由表状态为 `Good` 的节点，排除尚未验证的地址。
