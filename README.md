# Battery Hub Rust

极简 Windows 电量托盘程序，用来替代 100 MB 的 Electron 版本。支持：

- Windows 蓝牙设备电量
- ATK 鼠标电量（BitMouse / Holtek / Compx / NearLink / Hechi / Waizowl）
- 罗技设备电量（HID++ 2.0：Lightspeed / Bolt / Unifying 接收器及直连 USB）
- QMK / VIA 键盘电量（蓝牙 BAS 原生读取 + `0xFF60:0x0061` Raw HID `0xA4` 协议）
- Xbox 控制器电量（含 Xbox 无线适配器 / 2.4G 接收器）
- 原生任务栏电量条（嵌入 Windows 任务栏直接显示 1~4 台设备电量，透明融入深/浅色任务栏，自动避让 Argus 等任务栏组件，右键菜单可随时开关）
- 自适应 Windows 亮/暗黑模式（面板配色、DWM 深色标题栏、原生托盘深色菜单、自适应托盘图标）与 Per-Monitor V2 HiDPI
- 7 天 / 30 天电量历史曲线

## 体积与依赖

- `battery-hub-rust.exe`：约 **415 KiB**（单文件，无安装器）
- 不依赖 Electron、Node.js、.NET 运行时
- 只用 Windows 自带的 `cfgmgr32.dll`、`hid.dll`、`xinput1_4.dll`、`user32.dll`、`gdi32.dll`、`advapi32.dll`（及按需动态加载的 `dwmapi.dll` / `uxtheme.dll`）
- 界面全部是原生 Win32 + GDI，没有引入 egui / Slint / Tauri / 图表库
- 无第三方 crate，`cargo build --release` 即可复现

## 使用

1. 双击 `battery-hub-rust.exe`。
2. 托盘出现图标后：
   - **左键单击**：打开电量面板，查看设备列表和曲线
   - **鼠标悬停**：tooltip 显示设备电量和来源
   - **右键单击**：刷新 / 退出
3. 面板左侧选择设备，右侧切换“近 7 天 / 近 30 天”；**在线设备排在最上面**，离线设备灰显并标注“离线”，读取失败标注“待读取”。面板支持拖拽边框调整大小和最大化，曲线区域会跟着伸缩，最小尺寸 780×460。
4. 曲线横轴可缩放：在曲线区域**滚轮缩放**（以光标位置为中心）、按住左键**拖动平移**、**双击复位**回默认视图；鼠标悬停会显示该点的时间和电量。数据只覆盖几个小时时，默认视图会自动贴合数据，不会把一小段曲线压在横轴最右侧。
5. 程序每 60 秒自动扫描一次；重复启动只会保留一个实例。
6. 扫描和历史写入都在后台线程执行，不会卡住托盘菜单。

### 升级注意

如果旧版还在托盘里运行，先右键退出，或在任务管理器结束 `battery-hub-rust.exe`，再启动新版。否则单实例互斥会让新进程直接退出，看起来像“没有反应”。

### 历史记录

- 每 60 秒为在线设备追加一条采样，记录时间戳、设备 ID、电量。
- `%LOCALAPPDATA%\BatteryHubRust\history.tsv`，追加式 TSV，不重写整份历史。
- 滚动保留 30 天；文件超过 8 MB 时自动压缩一次。
- 关闭面板不会停止记录；退出程序后停止，重新启动会继续读取已有历史。

### ATK 鼠标

ATK 设备通过 Windows HID 直接读取，不需要 ATK 官方软件常驻。已移植的协议：

- BitMouse：`0xFF05/0x0001`，report 8
- Holtek：`0xFF10/0x0001`，product `0x10f0/0x10f1/0x1178`
- Compx：`0xFF02/0x0002` + `0xFF04/0x0002`
- NearLink / Hechi / Waizowl：按型号表匹配

接收器上的鼠标休眠、或协议暂时没有回应时，设备会保留为“待读取”，不会从列表里消失；连续两轮扫描都读不到才移除。

### 罗技（Logitech）设备

通过 Windows HID 直接走 **HID++ 2.0**（`VID 0x046D`、`Usage Page 0xFF00`），不需要安装 G HUB / Options+：

- 支持直连设备（`0xFF`）以及 Lightspeed / Bolt / Unifying 接收器槽位 `1..=6`
- 自动依次查询 `0x1004`（Unified Battery）、`0x1000`（Battery Level Status）、`0x1001`（Battery Voltage，兼容锂电与单节 AA 电压曲线），并通过 `0x0005` 读取真实设备名
- 蓝牙连接的罗技设备自动跳过 HID++ 路径，统一由 Windows 蓝牙通道读取，避免重复显示

### QMK / VIA 键盘

- **蓝牙模式**：若键盘蓝牙固件实现了标准 BLE Battery Service (BAS)，Windows 已通过蓝牙属性暴露，本程序会自动识别。
- **有线 / 2.4G 模式**：标准原厂 VIA 协议（`quantum/via.h`）本身没有定义电池指令，收到未知命令只会回复 `0xFF (id_unhandled)`，因此上位机无法从未经修改的原厂 VIA 固件中强行读取电量。
- **社区补丁支持**：对于刷了社区电量补丁（如 Keychron Max/Pro/HE `KC_GET_BATTERY` `0xA4` 补丁）或在固件 `raw_hid_receive` 中响应 `0xA4` 的 QMK/VIA 键盘，本程序会自动在 `0xFF60:0x0061` 接口上被动接收 2.4G 推送帧或主动查询 `0xA4` 并显示电量；未实现该指令的原厂键盘会被安全忽略，不会污染设备列表。可用 `battery-dump.exe` 的 `--- qmk/via raw hid ---` 段查看本机键盘的 VIA 协议版本和 `0xA4` 响应情况。

### Xbox 控制器

优先通过 Windows XInput 读取；XInput 返回 `BATTERY_TYPE_DISCONNECTED` 但 `XInputGetState` 仍为连接时，会先尝试 Windows.Gaming.Input 的 `Gamepad.TryGetBatteryReport()`，再回退读取 Xbox HID 输入报告的最后一个字节：

- 支持 Xbox 无线适配器（2.4G 接收器）和部分蓝牙连接
- XInput 电量档位映射为 5% / 35% / 65% / 100%
- `BatteryReport` 的剩余容量 / 满电容量换算成 0–100%
- HID 回退按原生 16 字节 GIP 载荷解析（Windows 读取时可能带 1 字节 report ID，共 17 字节），最后字节的低两位按 10% / 40% / 70% / 100% 映射
- 有线手柄没有电池，不会显示
- 两种方式都读不到时，手柄仍会以“待读取”出现在列表里，不再整行消失
- WGI / HID 回退读到的是“系统里第一个能读到的手柄”，无法对应槽位：只有恰好一个手柄待读取时才使用回退值；多个手柄同时待读取时全部显示“待读取”，避免电量串号

## 诊断

### `battery-dump.exe`

输出所有来源的当前结果，并附带 XInput 诊断。示例中的设备名、VID/PID/usage 和 HID 路径均已脱敏：

```text
[蓝牙]  Keyboard  82%  connected  bt:...
[ATK]   ATK 鼠标  65%  connected  atk:...
[Xbox]  Xbox 控制器 1  100%  connected  xinput:0
--- xinput ---
xinput: dll=xinput1_4.dll state_api=ok battery_api=ok
slot0 state=ok(0x0) battery=ok(0x0) type=alkaline level=full
...
--- wgi ---
Windows.Gaming.Input battery=67%
--- xbox hid ---
path=\\?\HID#VID_XXXX&PID_XXXX...
len=17 last=Some(3) bytes=01 ...
```

没有设备时仍会输出 XInput 诊断。`state=not_connected(0x48F)` 表示该槽位没有已连接的 XInput 控制器；`type=wired` 表示系统认为手柄走有线、没有电池；`type=alkaline/nimh` 才会显示电量。若 XInput 返回 `type=disconnected` 但 `state=ok`，程序会先看 `--- wgi ---`（Windows.Gaming.Input 的 BatteryReport），再尝试 `--- xbox hid ---` 里的 HID 报告；`last` 是原始标志字节，低两位对应电量档位，`bytes` 是完整报告，便于确认解析是否正确。

不想开终端时，直接双击 `battery-dump.cmd`，窗口会停在结果页。

扫描 ATK 时可能需要几秒。`offline` 表示系统里有这个设备但当前未连接；`no-reading` 表示 HID 接口在、但这轮没有读到电量。

### `hid-dump.exe`

列出系统当前可读取的 HID 接口：

```text
XXXX:XXXX  page=XXXX  usage=XXXX  ATK 鼠标  \\?\HID#VID_XXXX...
```

如果 ATK 鼠标在系统里能看到、但 `battery-dump.exe` 没有电量，把 `hid-dump.exe` 的输出发出来，按真实 VID/PID/usage 继续对协议。

**隐私提醒**：`hid-dump.exe` / `battery-dump.exe` 的输出包含完整设备路径（可能含设备序列号），蓝牙设备 ID（`BTHENUM\DEV_...`）内含蓝牙 MAC 地址。公开粘贴到 issue / 论坛前，请先把路径中的序列号和 `DEV_` 后面的地址打码，保留 VID/PID/usage 即可满足排查需要。

## 更新

### 0.4.3

- 将托盘动态电池图标从 16×16 升级为 32×32（高分屏更锐利），并在节日期间将电池略微下移，让圣诞帽、春节灯笼、元旦星芒、中秋弯月与万圣节南瓜比例更舒展、辨识度更高。
- 优化深/浅色任务栏下的装饰边缘对比度（圣诞帽檐增加分隔线与阴影，元旦/中秋金色在浅色任务栏下加深）。

### 0.4.2

- 新增轻量节假日微彩蛋（`src/festival.rs`，零动画、零定时器、零第三方依赖）：自动识别圣诞（12/24–25）、元旦/跨年（12/31–1/1）、春节（除夕–初三，内置 2026–2035 农历表）、中秋（八月十五）、万圣节（10/31）。
- 节日期间仅在三处做克制点缀：托盘 16×16 图标顶部微装饰与正常电量配色（低电量红/橙警告不受影响）、托盘 tooltip 祝福后缀、主面板副标题与「近 7 天 / 近 30 天」高亮按钮强调色；任务栏电量条保持纯净。
- 支持环境变量 `BATTERY_HUB_FESTIVAL=christmas|newyear|cny|midautumn|halloween|off` 预览或关闭。

### 0.4.1

- 新增原生任务栏电量条（类似 Argus / TrafficMonitor）：挂载为 `Shell_TrayWnd` 的 32 位预乘 Alpha 透明子窗口，直接把 1~4 台在线设备的名称与电量以紧凑的 1×2 / 2×2 排版显示在任务栏上，自动避让 `TrayNotifyWnd` 及旁边的第三方任务栏监控条（如 Argus）。
- 任务栏电量条自动跟随系统深/浅色任务栏配色与 HiDPI，低电量（≤25% / ≤15%）自动橙/红高亮；左键点击打开电量历史面板，右键菜单新增「显示任务栏电量」开关（持久化至 `%LOCALAPPDATA%\BatteryHubRust\taskbar.cfg`），Explorer 重启后自动重挂。

### 0.4.0

- 新增自适应 Windows 暗黑模式（Dark Mode）：自动读取系统亮/暗色主题并实时响应 `WM_SETTINGCHANGE`，同步适配面板配色、DWM 原生深色标题栏、Win32 原生深色托盘右键菜单与任务栏自适应动态电池图标。
- 新增 Per-Monitor V2 HiDPI 缩放支持（响应 `WM_DPICHANGED`），高分屏界面清晰锐利；侧边栏设备列表行数随窗口高度动态扩展。
- 新增罗技（Logitech）HID++ 2.0 支持（`VID 0x046D` / `0xFF00`，兼容 Lightspeed / Bolt / Unifying 接收器槽位 `1..=6` 与直连 USB，依次读取 `0x1004` / `0x1000` / `0x1001` 及 `0x0005` 设备名）。
- 新增 QMK / VIA Raw HID（`0xFF60:0x0061`）社区 `0xA4 (KC_GET_BATTERY)` 主动探测与 2.4G 推送帧被动监听；原厂未实现电量指令的键盘安全忽略不误报，并在 `battery-dump.exe` 中新增罗技 HID++ 与 QMK/VIA 诊断段。
- 性能优化与缺陷修复：修复隐藏托盘窗口误用 `HWND_MESSAGE` 导致收不到 `TaskbarCreated` / `WM_SETTINGCHANGE` 广播的问题；修复面板早退分支 GDI 句柄泄漏，改用 `BeginPaint`/`EndPaint`、按 DPI 缓存字体与 `DC_BRUSH`/`DC_PEN` 零分配绘制；历史写入改用 `BufWriter` 并消除压缩重复写盘；合并单次 HID 枚举并延迟读取设备字符串；清理 `MISSES` 过期条目。
- 面板曲线支持横轴缩放：滚轮以光标位置为中心缩放、拖动平移、双击复位；横轴刻度改为本地时间，悬停显示采样时刻和电量。
- 面板改为双缓冲重绘：鼠标悬停、拖动、缩放时整窗不再闪烁，同时省掉大量无意义的重复重绘。
- 默认视图在数据只覆盖很短一段时自动贴合数据，不再把几小时的数据压在 7 天横轴的最右侧。
- 修复 HID overlapped 读写超时后的内存安全隐患：取消 I/O 后等待 IRP 真正结束再释放缓冲，避免设备无响应时内核写入已释放内存。
- Explorer 崩溃/重启后自动恢复托盘图标（监听 `TaskbarCreated`）。
- 蓝牙连接状态改用 `System.Devices.Connected` 属性，不再用设备节点 IsPresent 一族属性误判在线。
- 多个 Xbox 手柄同时待读取时不再共用回退读数，全部显示“待读取”，避免电量串号；单手柄回退只初始化一次 WGI。
- 面板点击坐标按有符号 16 位解析，修复多显示器负坐标下的错位。
- CI：发布拆分为独立 job，`contents: write` 仅授予发布 job，其余默认只读。
- 补充 MIT LICENSE 与 Cargo.toml 元数据；README 增加诊断输出脱敏提醒。

### 0.3.5

- XInput 报 `BATTERY_TYPE_DISCONNECTED` 但 `state=ok` 时，先调用 Windows.Gaming.Input 的 `Gamepad.TryGetBatteryReport()`，用剩余容量 / 满电容量计算百分比。
- 保留 HID 报告回退；两条路径都读不到时继续显示“待读取”。
- `battery-dump.exe` 增加 `--- wgi ---` 段，直接显示 Windows.Gaming.Input 返回的电量。

### 0.3.4

- XInput 报 `BATTERY_TYPE_DISCONNECTED` 但 `XInputGetState` 为连接时，新增 Xbox HID 输入报告回退：读取 16/17 字节原生报告的最后一个字节，低两位按 10% / 40% / 70% / 100% 映射。
- 两种方式都读不到时，Xbox 手柄会显示为“待读取”，不再从设备列表消失。
- `battery-dump.exe` 增加 `--- xbox hid ---` 段：HID 路径、报告长度、最后一字节和完整十六进制报告，便于确认真实设备的编码。

### 0.3.3

- `battery-dump.exe` 增加 XInput 槽位诊断：DLL、`XInputGetState` / `XInputGetBatteryInformation` 错误码、电池类型和档位。
- 没有 Xbox 电量时会额外列出 Microsoft HID 接口，用于判断“系统看到了接收器但没有走 XInput”还是“接收器根本没被识别”。

### 0.3.2

- 面板改为可调整大小的原生 Win32 窗口：补上 `WS_THICKFRAME` / `WS_MAXIMIZEBOX`，支持拖拽边框和最大化。
- 加入最小窗口尺寸 780×460，避免缩小时曲线和统计区域被裁切；最大化时曲线区域自动扩展。
- 重新打开面板时保留最大化状态，不再强制恢复成普通大小。

### 0.3.1

- 设备列表改为**在线优先**：在线蓝牙 / ATK / Xbox 排在离线设备前面，避免被前 6 行截断。
- 离线设备灰显并标注“离线”；ATK 接口存在但本轮读不到电量时显示“待读取”，不再整行消失。
- 单次扫描漏掉的设备会保留两轮并标记离线，避免 ATK 接收器短暂休眠造成闪烁。
- 历史只记录在线且读到电量的设备，离线和待读取设备不再写入重复采样。

### 0.3.0

- 新增原生 Win32 电量面板：设备列表、7 天 / 30 天曲线、最低 / 平均 / 最高统计。
- 新增追加式历史存储，30 天滚动保留；不引入第三方 GUI / 图表库。
- 托盘左键打开面板，右键保留“刷新 / 退出”。
- 面板关闭只是隐藏，程序继续在托盘记录历史。

### 0.2.1

- 修复右键菜单打开时点“刷新”卡死：菜单弹出期间不再持有设备列表锁，避免扫描完成的 `WM_SCAN_DONE` 在同一线程重复加锁造成死锁。
- 菜单改用 `TPM_RETURNCMD` 处理“刷新 / 退出”，不依赖菜单通知消息。

## 构建

已测试工具链：`rustc 1.100.1`，target `x86_64-pc-windows-gnu`。

```powershell
cargo build --release
```

产物：

- `target\release\battery-hub-rust.exe`
- `target\release\battery-dump.exe`
- `target\release\hid-dump.exe`

`Cargo.toml` 已开启 `opt-level="z"`、LTO、`strip`、`panic="abort"`。

## 当前限制

- ATK BitMouse 协议已在 ATK 鼠标上读到真实电量；Holtek / Compx / NearLink / Hechi / Waizowl 分支仍以代码和单测验证为主。
- Xbox 的 Windows.Gaming.Input / HID 回退尚未在本机用真实接收器/手柄确认；`battery-dump` 会分别打印 `--- wgi ---` 和 `--- xbox hid ---` 供核对。
- 只支持 Windows 已经能识别电量的设备；系统本身读不到电量的设备，这个工具也读不到。
- 历史记录按设备 ID 关联；如果设备重装、换接收器或系统重新枚举出不同 ID，旧曲线会显示在旧 ID 下。
- 没有自定义电池图标、开机启动、安装器和自动更新。
- 程序未签名，Windows SmartScreen 可能提示。
