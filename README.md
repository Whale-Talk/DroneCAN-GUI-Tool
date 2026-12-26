# DroneCAN GUI Tool

[![Windows 和 Linux 检查](https://github.com/Whale-Talk/DroneCAN-GUI-Tool/actions/workflows/windows.yml/badge.svg)](https://github.com/Whale-Talk/DroneCAN-GUI-Tool/actions/workflows/windows.yml)
[![License](https://img.shields.io/badge/license-MIT-111111)](LICENSE)

中文桌面工具，使用 Rust 和 egui 实现。v0.2.1 重做了节点管理与八个设备面板，可直接筛选异常节点、核对参数差异，并在调节通道时同步查看反馈。双击启动后进入离线演示，无需 Python、Qt 或浏览器。

[查看 12 个页面和操作快捷键](docs/workspaces.md) · [参数草稿与复核](docs/parameters.png) · [电调给定与反馈](docs/equipment.png)

这是独立项目。功能基线为 [DroneCAN GUI Tool v1.2.28](https://github.com/DroneCAN/gui_tool/tree/v1.2.28)，通信遵循 DroneCAN v0 及[原有 DSDL 类型定义](https://github.com/DroneCAN/DSDL)。软件实现、参考报文互操作、物理设备验收分别记录在[功能对照与验证](docs/compatibility.md)中。

![节点监视和实时消息，全部使用合成数据](docs/overview.png)

## 快速体验

1. Windows x64 用户可从 [GitHub Actions](https://github.com/Whale-Talk/DroneCAN-GUI-Tool/actions/workflows/windows.yml) 成功运行的 Artifacts 下载压缩包，解压运行 **DroneCAN GUI Tool.exe**。也可从源码构建。
2. 演示会循环回放 30 秒合成日志。选择节点 51 查看左侧电调，点击转速小图打开信号曲线。「查看报文」仅显示与该节点有关的消息。
3. 在「总线报文」切换广播、请求、响应、告警。太阳或月亮按钮只切换消息区背景。单击复制按下鼠标时那条消息的载荷。「冻结列表」保留快照，后台继续接收。
4. 按 `Ctrl+Shift+B` 打开原始帧，选择任意一帧查看传输重组，按住 Shift 选择另一帧测量区间。按 `Ctrl+Shift+P` 打开独立绘图窗口，尝试 `msg.rpm` 和过滤条件 `msg.esc_index == 0`。
5. 侧栏「打开」读取原版二进制 CAN 日志，「导出」写出缓存中的最近 60,000 帧，「示例」恢复演示。切换数据源会清空当前会话，请先导出需要保留的内容。

## 工作区

| 入口 | 功能 |
| --- | --- |
| 节点监视 | 心跳、上下线、模式、运行时间、软硬件版本、UID 和遥测缩略图 |
| [总线报文](docs/monitor.png) | 传输方向、节点、类型、T-ID、解码摘要和载荷，支持筛选和冻结 |
| 实时曲线 | 常用遥测快速查看，另有多窗口 Y–T、X–Y、表达式绘图和 CSV 导出 |
| 节点参数 | GetSet 索引枚举、查找、复制、双击打开参数编辑 |
| [调试日志](docs/logs.png) | DEBUG、INFO、WARN、ERROR 独立日志缓存，支持停止捕获、冻结和清空 |
| [节点管理](docs/services.png) | 节点属性、统计、重启、参数读写与复读、保存和擦除、文件导入导出、动态 ID、文件服务和升级 |
| [设备面板](docs/equipment.png) | ESC、执行器、RTK、串口转发、统计、RemoteID、好盈电调、遥控器。操作见[设备面板说明](docs/panels.md) |
| [调试工具](docs/tools.png) | 逐帧监视、独立订阅、绘图、Rhai 控制台、适配器设置和 DSDL 类型库。用法见[调试工具](docs/tools.md) |

## 接入设备

在「连接设备」选择串口 SLCAN、串口自动识别、DroneCAN UDP 组播、MAVCAN 串口或 UDP/TCP、PCAN-Basic，Linux 也可以使用 SocketCAN。PCAN 需系统安装 PEAK 驱动库，SocketCAN 接口须预先配置。

- SLCAN 串口默认 115200，CAN 默认 1 Mbps。连接会初始化适配器。请核对设备和速率。
- 组播沿用 `mcast:N`，地址为 `239.65.82.N`，端口 57732。MAVCAN 会请求飞控转发 CAN 帧，支持目标系统、总线号、低带宽过滤和 MAVLink 2 签名。
- 连接后默认匿名，不主动发布 DroneCAN 消息。串口初始化、MAVLink 转发请求和适配器指令仍会与设备交互。确认 ID 空闲后，在「连接设置」应用本地节点 ID，开启心跳、节点信息查询和主动服务。
- 需要 CAN FD 时，确认总线与适配器均支持，并匹配仲裁段与数据段设置。切换物理总线会开启新会话。
- **主动控制和写入必须单独确认。** 升级前核对目标和镜像。普通文件共享只添加允许总线节点读取的内容。实机电调和执行器测试应在独立台架进行，移除螺旋桨并确保能够切断动力。

### 使用边界

尚未用实体飞控、适配器和执行器完成验收。现阶段请保留原版工具。控制周期受操作系统、界面刷新与总线带宽限制。固件传输结束不代表远端刷写成功，需重新核对目标版本。交互控制台改用 Rust 的 Rhai 引擎，旧 IPython 脚本需改写。当前仅支持 DroneCAN v0，未加入其他私有协议。

## 构建与验证

使用稳定版 Rust 及系统编译工具。Windows 推荐安装 Visual Studio C++ Build Tools 与 Windows SDK，Linux 需桌面图形环境及中文字体。SQLite 通过 rusqlite 随程序构建，PCAN-Basic 在运行时加载。

```sh
cargo run --release --locked
cargo test --locked --all-features
cargo fmt --check
cargo clippy --locked --all-targets --all-features -- -D warnings
```

查看[源码与互操作验证](docs/compatibility.md)、[浅色消息界面](docs/light.png)、[第三方说明](THIRD_PARTY.md)以及 [MIT 许可证](LICENSE)。
