# 通信兼容性与验证记录

## 实现分层

| 文件 | 职责 |
| --- | --- |
| [link.rs](../src/link.rs) | 串口初始化、SLCAN 文本帧、UDP 组播套接字、独立收发线程及有界接收队列 |
| [capture.rs](../src/capture.rs) | 上游二进制日志、时间戳和组播包封装 |
| [wire.rs](../src/wire.rs) | 29 位标识符、帧尾、传输重组、类型签名 CRC 初值 |
| [model.rs](../src/model.rs) | 节点生命周期、常用 DSDL 字段、心跳、信息服务、只读参数枚举和曲线缓存 |
| [ui](../src/ui/) | 桌面窗口、中文字体、仪表、过滤、滚动表格、曲线和回放控制 |

实时输入与回放均经过同一个 Monitor。演示模式不打开端口。SLCAN 使用上游的空命令、C、S0 至 S8、O、F 初始化顺序。USB 串口控制命令与发送到 CAN 总线的 DroneCAN 帧是两个层次。匿名模式只限制后者。

经典 CAN 上，NodeStatus 的消息类型 ID 为 341，离线超时为 3 秒。主动模式使用本地 ID 发送约 1 Hz 的心跳，并在收到未识别节点心跳后查询 GetNodeInfo。参数枚举使用服务 11，按索引发送空 Value，优先级 30。响应后间隔约 100 ms 查询下一项，空名称表示结束。请求超时为 1 秒，最多重试 5 次。GUI 调度、操作系统和适配器延迟都会影响实际间隔。

## 对照基线

- [GUI Tool v1.2.28](https://github.com/DroneCAN/gui_tool/tree/c8d02aac5b287abbe5bd0cb3b04b898ef2e9ee0a) 的连接窗口、本地节点和参数流程。
- [DroneCAN 传输层规范](https://dronecan.github.io/Specification/4.1_CAN_bus_transport_layer/) 与 [DroneCAN DSDL](https://github.com/DroneCAN/DSDL) 的类型定义。
- [dronecan 1.0.27](https://pypi.org/project/dronecan/1.0.27/) 的 Transfer、file、mcast、slcan 和 NodeMonitor。参考库只在开发对照时使用。

## 实测记录

1. 用参考库的 Transfer 和 file 驱动生成 [demo.can](../assets/demo.can)。该 30 秒离线样本有 6 个模拟节点，共 5,447 帧、1,756 条传输。测试字段包括负载转速、GNSS 经纬度和 RTK 状态、电池电量、参数值及调试文本。
2. Rust 读取、重组并按原始基准时间写回，结果与样本逐字节一致。原版库重新读取这份输出，并成功解析全部传输。
3. Rust 模拟本地节点 127，生成 13 帧。原版库成功解析 GetNodeInfo 请求、NodeStatus、空 Value 的 GetSet 索引 0 请求，以及目标节点 42、传输 ID 7 的多帧 GetNodeInfo 响应。
4. 本机 UDP 回环使用参考数据报检查收发字节。未向外部组播网络、实体适配器或飞控发送测试帧。
5. 本机 Windows x64 窗口检查覆盖 1380 × 856 和 1040 × 730 逻辑尺寸。自动化点击测试覆盖节点选择、参数和报文跳转、冻结列表、页面切换、暂停和重播。

运行 `cargo test --release --locked` 可重复执行仓库中的 Rust 用例，包括参考样本和异常帧。第 2、3 项的外部参考库回读为独立交叉检查。运行时不加载参考库。

## 仍需台架验证

- 已验证 SLCAN 的文本格式，尚未逐款验证适配器握手、USB 断开、串口吞吐、设备时间戳和实际总线速率。实时日志使用主机处理时间，不能用来测量线上的微秒级时延。
- 组播测试仅覆盖包格式及本机回环。多网卡路由、组播成员关系、网络丢包及跨设备联通性仍需验证。
- 首次接入建议用独立测试总线，将原版和 Rust 版在相同条件下分别采集，比较节点列表、状态、原始帧和参数快照。两端主动工作时应使用不同的本地 ID。
- 本工具目前没有全量 DSDL 加载器，不能把未解码、未知类型或仅缓存的 CAN FD 帧当作已通过应用层兼容验证。
