# 调试工具

从左侧「调试工具」打开各窗口。可同时打开多份监视器、订阅器和绘图器，各自拖动、缩放和关闭。打开或重新播放另一份日志、切换总线、断开连接时清空上一会话的窗口任务。

| 快捷键 | 工具 | 使用要点 |
| --- | --- | --- |
| Ctrl+Shift+B | 总线监视器 | 包括标准帧和 FD 帧。单击一行重组整条传输，右键查看类型定义。点击方向列标记，Shift 选择另一行测量时间差和平均帧率 |
| Ctrl+Shift+S | 消息订阅器 | 默认列出当前活跃类型，勾选「全部类型」可查看其他类型。节点 0 表示全部来源。支持正则过滤、大小写、频率估计和 YAML 导出 |
| Ctrl+Shift+P | 绘图器 | 选择类型，填写表达式和可选条件，指定颜色后添加。可缩放、测量、暂停、重置时间和导出 CSV |
| Ctrl+Shift+T | 交互控制台 | 执行 Rhai 脚本，Ctrl+Enter 运行。控制台有独立发送开关，关闭窗口会取消调度 |
| Ctrl+Shift+A | 适配器控制 | 在支持 CLI 的 SLCAN 设备上显示状态、配置和命令行。适配器的配置写入与远程节点参数是两个独立操作 |
| Ctrl+Shift+1 至 8 | 设备面板 | 按原版菜单顺序直达[对应面板](panels.md) |

![总线监视器](raw.png)

原始帧窗口首次打开时回填当前缓存，最多 60,000 帧。停止捕获会放弃该窗口停止期间的新数据；暂停显示会冻结画面，同时继续更新后台缓存。高负载下应关注主窗口底部的丢帧计数。时间列以会话开始为零点，实时记录使用主机驱动处理帧的单调时钟，日志回放使用文件时间戳。

## 绘图表达式

表达式在每条符合数据类型和节点条件的传输上计算。可用变量为 `msg`、`src`、`tid` 和 `t`。Rhai 对两个整数执行整数除法，需要小数时请用浮点常量。

| 场景 | 类型 | X | Y | 条件 |
| --- | --- | --- | --- | --- |
| 转速随时间 | uavcan.equipment.esc.Status | 时间 | `msg.rpm` | `msg.esc_index == 0` |
| 功率随时间 | uavcan.equipment.esc.Status | 时间 | `msg.voltage * msg.current` | `src == 51` |
| 电流与转速散点图 | uavcan.equipment.esc.Status | `msg.current` | `msg.rpm` | `src == 52` |
| 经度与纬度 | uavcan.equipment.gnss.Fix2 | `msg.longitude_deg_1e8 / 100000000.0` | `msg.latitude_deg_1e8 / 100000000.0` | `msg.status == 3` |

每个窗口最多保存 16 条曲线，每条 12,000 点。X 和 Y 取自同一条消息。切换 Y–T / X–Y 会清空当前窗口曲线。单击确定参考点，移动鼠标读取差值。订阅窗口显示最近 100 条，保存时包含当前匹配缓存的最多 1,000 条。

![绘图器](plotter.png)

## 交互控制台

原版控制台的总线操作改用 Rust 的 Rhai 接口。不能直接运行 Python、IPython 魔法命令、第三方 Python 包或 Qt 对象操作。以下示例只读取离线数据。

```rhai
print_yaml(nodes);
subscribe("uavcan.equipment.esc.Status", "print(msg.rpm)");
periodic(1000, 3, "print(now)");
```

`now` 为会话秒数，`nodes` 是执行脚本时的节点快照，`local_id` 为本地 ID。回调中还可读取 `msg`、`src` 和 `tid`。离线演示暂停时会话计时也暂停。任务号显示在输出区。

| 函数 | 参数与行为 |
| --- | --- |
| `subscribe(type, callback)` | 订阅广播，省略回调时打印 YAML。类型可用完整名称或编号字符串 |
| `periodic(ms, count, callback)` | 周期和执行次数，次数 0 表示持续 |
| `defer(ms, callback)` | 延迟执行一次，时间单位为毫秒 |
| `stop(id)` | 停止指定任务，0 停止全部 |
| `request(type, node, data)` | 向指定节点发起服务请求并等待匹配的应答，目标和服务类型应匹配 |
| `serve(type, callback)` | 为本地节点注册服务，回调返回响应字段映射。保留内置的节点信息与文件服务 |
| `broadcast(type, data)` | 广播指定消息。请求与广播均允许在最后追加优先级 0 到 31 |
| `can_send(id, bytes, extended, fd)` | 发送一条原始 CAN 帧，FD 帧须在连接设置中先启用 |

回调参数为 Rhai 代码字符串，字段使用映射，例如 `#{}`。脚本总线发送需连接、设置本地 ID 并显式允许控制台发送。原始帧和脚本操作不经过设备面板的控件检查，运行前需核对完整脚本。脚本引擎不提供 Python 运行时和通用系统命令。

## DSDL 类型库

打开「调试工具 → DSDL 类型库」可按 ID、名称或命名空间查找原始定义、类型签名和 CRC 初始值。自定义目录示例为 `my_types/vendor/42400.Sensor.uavcan`，选择 `my_types`。程序也读取环境变量 `DroneCAN_CUSTOM_DSDL_PATH`。

```text
uint16 sequence
float32 voltage
uint8[<=32] label
```

支持 DroneCAN v0 的基本字段、复合类型、定长/变长数组、联合体、服务请求与响应和签名覆盖。常量原文可查，不执行自定义常量表达式。解析失败、重复类型或 ID 冲突会保留上一次成功加载的类型库。更换定义后重新打开日志可重新解析旧传输。
