# DroneCAN GUI Tool v0.2.0 功能对照与验证

基线为 [DroneCAN GUI Tool v1.2.28](https://github.com/DroneCAN/gui_tool/tree/c8d02aac5b287abbe5bd0cb3b04b898ef2e9ee0a)。以下表格按原版实际菜单和操作流程组织。代码覆盖、软件互操作与真实设备验收是三个独立结论。

## 功能对照

| 原入口 | Rust 位置及能力 | 已知差异与边界 |
| --- | --- | --- |
| Setup、Local Node、Adapter Settings | [连接设置](../src/ui/adapters.rs) 和 [驱动](../src/link.rs)。串口自动检测、SLCAN、MAVCAN、SocketCAN、PCAN-Basic、UDP 组播、CAN FD、节点号、MAVLink 目标系统、签名和过滤 | MAVCAN 使用单一对端。切换物理总线限匿名状态，低带宽过滤指令没有独立回执。断线后不自动恢复主动发送 |
| Node Monitor、Node Properties | [节点信息](../src/model.rs)、[管理界面](../src/ui/services.rs)。身份、版本、VCS、镜像 CRC、证书、厂商状态、重启和传输统计 | 同 ID 的非零 UID 改变时清除旧参数和操作，不能通过未知硬件身份推断是原设备 |
| Parameters | [参数服务](../src/services/params.rs)。按索引读取、按名复读、编辑、恢复默认、逐项发送与复核、导入导出 .parm、保存及擦除。AM32 参数支持字节与文本转换 | 在「节点管理 → 参数配置」执行。回读与写入不符即中止后续队列。写入成功和写入非易失存储是不同步骤 |
| Dynamic Node ID Allocation | [集中式分配器](../src/services/dna.rs)。三阶段分配、保留在线 ID、UID 复用、兼容原版 SQLite 分配表 | 需显式启动，应避免同一网络存在多个集中式分配器 |
| File Server、Firmware Update | [文件服务](../src/services/files.rs) 和 [镜像解析](../src/services/image.rs)。GetInfo、Read、BeginFirmwareUpdate，支持 BIN、Intel HEX、APJ、PX4、AMJ | 仅提供用户授权的只读文件或目录。升级使用镜像快照，限制目标节点，最大 64 MiB。请求被拒绝、不同 UID 或超时将停止该次供应。收到升级服务应答不等于刷写成功 |
| Log Messages | [彩色日志](../src/ui/messages.rs)。级别、节点、来源、正文、搜索、暂停、停止捕获和清空 | 时间显示相对秒数。日志与总线传输各保留最近 4,096 条，原始帧缓存 60,000 条，回放上限 64 MiB |
| Bus Monitor | [原始帧监视器](../src/ui/workbench/raw.rs)。标准/扩展、经典/FD、方向、时间、ID、Hex、ASCII、重组解析、标记、区间时间差和帧率、定义查看、过滤和 CSV | 使用主机驱动处理时间或日志时间，不能当作硬件时间戳 |
| Subscriber、Plotter | [订阅与绘图](../src/ui/workbench/analyzer.rs)。活跃或全部类型、节点过滤、字段显示、YAML、频率、正则、Y–T、X–Y、多曲线、条件、缩放和测量 | 窗口位于同一个原生工作区，可移动和调整大小。表达式使用 Rhai，不能原样粘贴所有 Python 表达式 |
| Interactive Console | [控制台](../src/ui/workbench/console.rs)。订阅、服务请求及应答、广播、延时、周期、停止、YAML、原始帧 | 没有 Python/IPython 与 Qt 运行时。Rhai 接口和示例见[工具说明](tools.md) |
| CAN Adapter Control Panel | 支持 CLI 的适配器可查看状态、读取与修改配置、执行命令 | 状态以逐行字段显示，不提供通用嵌套 YAML 编辑器。实际支持由适配器决定 |
| Panels | [八个设备面板](panels.md)。电调、执行器、RTK、串口转发、通信统计、RemoteID、好盈和遥控器 | 设备控制有显式启动、超时和退出逻辑。高频实际周期需测量。原版 RC Bind 只记录接收机 ID，未定义额外的配对命令 |
| Help、File | 关于、项目与官网链接、会话日志目录、Ctrl+Q 退出 | 会话日志记录本工具的状态提示，不包含 Python 内部诊断信息 |

## 协议对照

- [DSDL](../src/dsdl.rs) 内置 147 份原始类型定义，覆盖 uavcan、dronecan、ardupilot、com、cuav、mppt。根据类型源定义计算 CRC-64-WE 签名、复合签名与传输 CRC 初值。测试基线为 [dronecan 1.0.27](https://pypi.org/project/dronecan/1.0.27/)，额外加载该发行包附带的 mppt 命名空间。
- [传输层](../src/wire.rs) 保留原有标识符、服务方向、优先级、传输 ID、切换位和 CRC。经典 CAN 使用尾数组优化，CAN FD 根据定义携带数组长度与 DLC 对齐。消息层显示重组后的逻辑载荷，物理字节请查看原始帧监视器。
- [捕获与回放](../src/capture.rs) 使用原版二进制 filein/fileout 和 mcast 格式。未知多帧类型保留载荷并标记 CRC 未核验。主页面仅摘要展示常用类型，完整定义与字段可通过订阅器和原始帧查看。

## 可复查的测试

| 验证项 | 输入与检查 |
| --- | --- |
| [签名](../tests/signatures.tsv) | 147 个类型签名逐个比对参考实现 |
| [传输向量](../tests/dsdl.rs) | 126 个带 ID 的类型，服务分开检查请求与响应。155 种消息或服务方向各有默认值和非零值，共 310 组，分别检查经典 CAN 和 FD 的载荷、分帧、字节及接收重组 |
| [原版示例日志](../assets/demo.can) | 30 秒、6 个合成节点、5,447 帧、1,756 条传输。验证日志字节往返、字段解码、跨经典 CAN 和 FD 的重组，以及被动回放不发送 |
| [服务测试](../src/services/tests.rs) | 模拟节点逐项确认、复读不一致、超时、设备身份更换、动态 ID、升级握手、文件读取、固件撤销与 bootloader 重连 |
| 驱动与面板 | 本机 TCP/UDP 回环、MAVLink 与签名参考数据、SLCAN 文本与 FD DLC、PCAN ABI、SocketCAN 布局、执行器和电调编码、失焦与停止、RemoteID 签名、RTCM 分片、串口隧道 |
| 界面 | 1380 × 856 和 1040 × 730 逻辑尺寸，验证导航、点击、快捷键和被动操作。截图均来自程序内置示例 |

```sh
cargo test --locked --all-features
cargo test --locked --test dsdl
cargo test --locked --lib services::
cargo test --locked --lib panels::
cargo test --locked --lib link::
```

## 尚未完成的设备验收

此次工作不连接用户的物理总线，不向真实硬件写参数、重启、升级或下发控制量。USB 串口握手、实物 PCAN、SocketCAN 和 CAN FD、飞控桥接、厂家扩展、跨设备仲裁与负载、设备升级后的启动和实际电机输出，均需在匹配的台架上逐项验收。已进入操作系统、适配器或硬件的命令不能由界面撤回。
