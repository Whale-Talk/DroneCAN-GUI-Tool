# 上游与第三方组件

本仓库为独立 Rust 实现，保留上游版权及 MIT 许可文本，见 [LICENSE](LICENSE)。

- [DroneCAN GUI Tool](https://github.com/DroneCAN/gui_tool/tree/v1.2.28) 提供工作流参考。
- [pydronecan](https://github.com/DroneCAN/pydronecan) 和 [DSDL](https://github.com/DroneCAN/DSDL) 提供协议、驱动格式与互操作对照。仓库中的 demo.can 由软件生成，不含真实设备日志。
- [egui / eframe](https://github.com/emilk/egui) 提供窗口与绘制框架。[egui-phosphor](https://crates.io/crates/egui-phosphor) 提供 [Phosphor](https://github.com/phosphor-icons/core) 图标。
- [serialport](https://github.com/serialport/serialport-rs) 用于串口访问，按 MPL-2.0 发布，未修改该库源码。[socket2](https://github.com/rust-lang/socket2) 用于 UDP 套接字设置。
- 其余依赖及版本见 [Cargo.lock](Cargo.lock)。各依赖保留原有许可证。中文字体从本机系统加载，仓库中不包含系统字体文件。

## v0.2.0

- [assets/dsdl.json](assets/dsdl.json) 包含 dronecan 1.0.27 发行包随附的 DroneCAN DSDL 源定义，采用 [DSDL MIT 许可证](assets/DSDL-LICENSE.txt)。程序用 Rust 在本地解析，未打包 Python 解释器。
- Rust 应用使用 [egui_plot](https://crates.io/crates/egui_plot)、[Rhai](https://rhai.rs/)、serde_json、regex、base64 和 flate2 等组件。动态 ID 数据库使用 [rusqlite](https://github.com/rusqlite/rusqlite) 与随程序编译的 SQLite。PCAN 调用用户系统中的厂商驱动库。
- RemoteID 和 MAVLink 互操作使用 ed25519-dalek、blake2、sha2、subtle、getrandom 和 zeroize。对照测试使用合成数据，不附带实际设备的密钥和日志。
