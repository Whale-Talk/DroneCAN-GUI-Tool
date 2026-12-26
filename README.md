# DroneCAN GUI Tool

[![Windows](https://github.com/Whale-Talk/DroneCAN-GUI-Tool/actions/workflows/windows.yml/badge.svg)](https://github.com/Whale-Talk/DroneCAN-GUI-Tool/actions/workflows/windows.yml)
[![License](https://img.shields.io/badge/license-MIT-078579)](LICENSE)

用 Rust 和 egui 重写的 DroneCAN 中文桌面工具。可在同一窗口查看节点状态、遥测曲线和实时消息，也支持读取参数和回放日志。可执行文件无需 Python、Qt、浏览器或网络服务。

这是独立维护的项目。界面工作流参考 [DroneCAN GUI Tool v1.2.28](https://github.com/DroneCAN/gui_tool/tree/v1.2.28)，通信沿用 [DroneCAN v0 规范](https://dronecan.github.io/Specification/4.1_CAN_bus_transport_layer/) 与上游 DSDL。未引入私有报文或自定义握手。

![中文节点监视界面，使用软件生成的示例数据](docs/overview.png)

## 快速体验

在 Windows x64 上，打开 [Windows 构建记录](https://github.com/Whale-Talk/DroneCAN-GUI-Tool/actions/workflows/windows.yml)，从成功运行的 Artifacts 中下载压缩包，解压后运行 `DroneCAN GUI Tool.exe`。也可以从源码构建。

1. 程序以离线演示启动。示例包含飞控、GNSS、两台电调、电源和空速计。所有数据均为合成数据，警告状态也用于演示。
2. 在「节点监视」中选中 51 号节点，点击右侧转速小图打开完整曲线。点击「查看参数」或「查看报文」可跳到该节点的记录。
3. 「打开日志」支持原版 Python DroneCAN 的二进制 CAN 日志。可暂停、继续、从头播放。点击「示例回放」可返回内置演示。
4. 「导出日志」保存当前缓存中最近 60,000 帧。「冻结列表」只暂停报文列表滚动，采集仍会继续。

## 查看彩色消息

首页下方显示整条总线的消息。可切换「广播」「请求」「响应」「告警」，也可先冻结列表再展开查看。展开会保留当前分类和冻结内容。太阳或月亮按钮只切换消息区的背景，其他区域保持黑白。

| 字段 | 如何辨认 |
| --- | --- |
| 方向与节点 | RX、TX 有不同箭头和颜色。同一节点作为发送方或接收方时使用相同的颜色。不同节点可能同色，请以编号为准 |
| 数据类型 | 心跳为蓝、电调为绿、GNSS 为紫、空速为青、电池为粉。服务请求和响应另有文字标识 |
| 告警 | 节点健康异常、主动报告离线和 WARN、ERROR 日志会加上黄色或红色边线与底色 |
| 调试日志 | 按 DEBUG、INFO、WARN、ERROR 筛选，分别显示级别、节点、来源和正文。等级由消息字段决定 |

「总线报文」支持搜索类型名称、解码内容或节点编号。悬停查看完整摘要和原始载荷预览，单击复制全部载荷。

[深色报文](docs/monitor.png) · [浅色消息区](docs/light.png) · [分级调试日志](docs/logs.png)

## 接入设备

- **串口 SLCAN** 选择或填写端口，并核对串口波特率和 CAN 速率。默认值为 115200 和 1 Mbps。连接会重置适配器解析器并按所选速率打开通道。
- **UDP 组播** 选择与对端一致的逻辑总线号。沿用 pydronecan 的 `mcast:N` 格式，使用 `239.65.82.N` 和 UDP 端口 57732。
- **匿名监听** 连接后默认不发送 DroneCAN 帧。能看到心跳但缺失节点名时，可先观察网络，确认有空闲的本地 ID。
- **主动查询** 在「连接设置」中显式应用未占用的本地节点 ID 后，程序会发布心跳、请求节点信息并响应信息查询。点击「读取参数」按索引发送只读 GetSet 请求。断开可结束主动会话。

日志回放与设备连接互斥。连接设备会开启新会话，需留存当前缓存时请先导出。连接设置中的 ID 冲突检查仅依据已观测的节点，无法发现全部静默设备。

## 当前覆盖范围

| 领域 | v0.1.1 已实现 | 当前边界 |
| --- | --- | --- |
| 传输 | 经典 CAN 扩展帧，广播及服务识别，单帧与多帧，已知类型 CRC 校验 | CAN FD 帧可留存，未实现 FD 载荷解码。未知多帧类型标记为 CRC 未核验 |
| 诊断 | 节点状态、软硬件版本、唯一 ID、超时、筛选、复制载荷、调试日志 | 传输列表保留最近 4,096 条，回放文件上限 64 MiB |
| 遥测 | ESC Status、GNSS Fix2、电池、空速、KeyValue 等常用字段 | 支持的类型与字段是上游的子集，曲线每路最多缓存 3,600 点 |
| 参数 | GetSet 枚举、当前值、默认值、上下限 | 只读，不支持写入和持久化 |
| 接口 | SLCAN、UDP 组播、原版二进制日志 | 尚未接入 MAVCAN、SocketCAN、PCAN 原生驱动 |

尚未移植动态节点 ID 分配、固件升级、远程重启、电调或执行器控制、脚本控制台等功能。首版经过离线和本机回环验证，尚未在物理 CAN 台架上验收。请保留原工具供未覆盖的工作流使用。

## 从源码构建

建议先在 Windows x64 使用稳定版 Rust 和 Visual Studio C++ Build Tools，包含 Windows SDK。GNU 工具链也可使用配套的 MinGW-w64。Windows 中文字体优先使用微软雅黑。

```powershell
cargo run --release --locked
cargo test --locked
cargo fmt --check
cargo clippy --all-targets --all-features --locked -- -D warnings
```

程序入口在 [src/main.rs](src/main.rs)，界面和协议分开实现。参见[架构和互操作验证](docs/compatibility.md)、[总线报文截图](docs/monitor.png)及[第三方说明](THIRD_PARTY.md)。

## License

本项目按 [MIT](LICENSE) 许可发布。DroneCAN 及上游项目名称归各自维护者使用。本仓库与官方发行渠道相互独立。
