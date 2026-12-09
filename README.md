# computeruse (`cu`)

> 桌面自动化 Sidecar —— 一个 Rust crate，产出 `memoc_cu.exe`。
> 既能当**独立进程**跑（NDJSON over stdio，宿主逐条下发请求），
> 也能当**库**被别的 Rust 项目直接依赖。

[![Rust](https://img.shields.io/badge/rust-1.97.1-orange.svg)](https://www.rust-lang.org/)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

| | |
|---|---|
| crate 名 | `cu` |
| 可执行文件名 | `memoc_cu.exe`（Windows）/ `memoc_cu`（Linux） |
| 版本 | 0.1.0 |
| Rust | edition 2021，`rust-version = 1.97`，工具链锁定 `1.97.1` |
| 平台 | Windows 为主（截图 / UIA / 隐藏桌面 / 剪贴板依赖 Win32）。**Linux 侧未验证** —— 代码里有 `cfg(unix)` 分支、`assets/onnxruntime/` 也给了 `libonnxruntime.so` 的下载指向，但本仓的开发与测试都在 Windows 上做的，Linux 能不能跑通没有实测 |
| 动作数 | **122**（`DesktopAction` 枚举，snake_case） |

---

## 目录

- [这是什么](#这是什么)
- [快速开始](#快速开始)
- [运行准备：OCR 引擎与模型](#运行准备ocr-引擎与模型)
- [三种模式](#三种模式)
- [NDJSON 协议](#ndjson-协议)
- [CLI 选项](#cli-选项)
- [环境变量](#环境变量)
- [能力清单（122 个 action）](#能力清单122-个-action)
- [作为 lib 依赖](#作为-lib-依赖)
- [配置口径](#配置口径)
- [测试与示例](#测试与示例)
- [目录结构](#目录结构)
- [与 memoc 的关系](#与-memoc-的关系)
- [许可](#许可)

---

## 这是什么

一个**桌面自动化引擎**，把「看见屏幕 + 操作输入 + 读懂文字 + 驱动浏览器」这些能力
封成一个进程，既能独立跑，也能嵌进别的程序。

核心是三块：

- **屏幕与输入** —— 截图、找图、点击、输入、按键、滚动、拖拽、移动鼠标、等待；
  窗口的枚举 / 激活 / 移动 / 缩放 / 最小化 / 还原 / 关闭；UIA 元素树与语义定位。
- **文字识别（OCR）** —— ONNX Runtime 跑 PP-OCRv3 检测 + 识别 + 方向分类；
  在此之上还有**表格抽取**（按版式 profile 分格，输出行记录 + Markdown）。
- **浏览器驱动** —— 71 个 `browser_*` 动作，覆盖导航、点击、填表、截图、网络拦截、
  console 捕获、下载、Cookie / localStorage、视口与 UA 模拟、触摸与设备模拟等。

外加一组**安全与隔离**能力：隐藏桌面（程序跑在用户看不见的桌面上）、无感哨兵
（用「用户桌面零变化」的可验证判据证明无感）、进程父守护、Windows Sandbox 档。

**一句话定位**：把「让 AI 操作这台电脑」这件事，做成一个可被脚本驱动、可被协议调用、
可被当库用的独立引擎。

---

## 快速开始

### 1. 构建

```bash
git clone https://github.com/parthur2/computeruse.git
cd computeruse
cargo build --release
```

产物：`target/release/memoc_cu.exe`

> ⚠️ **必须 `cd` 进仓库目录再跑 cargo。**
> `.cargo/config.toml` 里配了静态 CRT（`-C target-feature=+crt-static`），
> 而 **cargo 是按「当前工作目录」发现 `.cargo/config.toml` 的，不是按 `--manifest-path`**。
> 在别处用 `cargo build --manifest-path <路径>` 会**静默丢掉**这个选项 ——
> 产物看着能跑，装了 VC++ 运行库的机器上没事，换台没装的机器就起不来。

静态 CRT 的意义：产物自带 C 运行时，目标机**不需要**装 Microsoft Visual C++ Redistributable。

### 2. 准备 OCR 引擎与模型（只有用 OCR 才需要）

截图 / 点击 / 键盘这类动作不需要任何外部文件。
一旦用到 `find` / `find_all` / `ocr_table` / `ui_tree`（UIA 的 OCR 合并模式），
就需要 **ONNX Runtime 动态库** + **三个 .onnx 模型**。

**这些二进制不入库**（本仓库 `.gitignore` 已排除），而是给出「下载指向标记」：

👉 **[`assets/onnxruntime/README.md`](assets/onnxruntime/README.md)** —— 逐步下载与放置
👉 **[`assets/onnxruntime/manifest.json`](assets/onnxruntime/manifest.json)** —— 机器可读版
（每个文件的来源 URL / 字节数 / SHA256 / 放置路径）

一句话版本：

```
<exeDir>/
├── memoc_cu.exe
└── onnxruntime/
    ├── onnxruntime.dll              ← 官方 v1.31.1 release
    └── models/
        ├── ch_PP-OCRv3_det_infer.onnx
        ├── ch_PP-OCRv3_rec_infer.onnx
        └── ch_ppocr_mobile_v2.0_cls_infer.onnx
```

模型文件名是**硬编码**的（`src/computeruse/ocr/engine.rs`），不能改。
不想摆目录就用环境变量：`MEMOC_ORT_DLL` 指 dll、`MEMOC_ORT_MODELS` 指模型目录。

### 3. 跑一下

```bash
# 常驻模式：从 stdin 读一行请求，回一行响应
echo '{"tool_name":"r_c_use","args":{"action":"capture"}}' | ./target/release/memoc_cu

# CLI 模式：跑脚本文件
./target/release/memoc_cu -script=steps.cu --json

# 看用法
./target/release/memoc_cu --help
```

---

## 三种模式

**同一个可执行文件**，派分判据只有一处（`src/cli/args.rs` 的 `dispatch()`）：

| 启动方式 | 模式 | 行为 |
|---|---|---|
| **不带参数** | 常驻（stdio） | 从 stdin 逐行读 NDJSON 请求，逐条回一行响应；stdin 到 EOF 就退出。**宿主用的就是它** |
| `-script=<文件>`… | CLI | 顺序执行脚本文件，跑完按退出码退出，**不读 stdin** |
| `-agent=<目录>` | agent | 常驻轮询 `<目录>/in` 里的命令文件，结果写 `<目录>/out`。跑在 Windows Sandbox 客户机里 |
| `-setup-sandbox-reset` | setup | 一次性注册容器栈恢复计划任务（需管理员），跑完即退 |

派分规则：

- argv 为空 ⇒ **常驻 stdio**（逐字不变，这是不变式，`tests/cli_mode.rs` 钉住）
- 有 ≥1 个 `-script` ⇒ **CLI**
- 有参数但**没有** `-script` ⇒ **报错退 2**（不是「静默忽略」—— 用户敲了 `--id=x` 却什么都没发生，比报错难查得多）
- `--help` / `-h` ⇒ 印用法，退 0

### 脚本文件格式

JSONL，**一行一个步骤**；空行与 `//` 开头的行跳过。

```jsonl
{"action":"launch_app","app":"notepad.exe"}
{"action":"type","text":"hello"}
{"action":"key","key":"Enter"}
```

支持 `goto` 循环、函数定义与变量（详见 `src/computeruse/script_engine/`）。

---

## NDJSON 协议

### 请求

```json
{"tool_name": "r_c_use", "args": {"action": "capture"}}
```

`tool_name` 缺省按 `r_c_use` 处理；`args` 就是一条完整的 `DesktopRequest`。
目前只实现了 `r_c_use` 一个工具名，传别的会得到「未知工具」。

### 响应

```json
{"success": true, "error": null, "data": { ... }}
```

> 🔴 **响应信封只有一层。**
> `success` / `error` / `data` 三字段由 `encode_response` 唯一构造，
> 真实负载就在 `data` 里，**不是 `data.data`**。
>
> 这里曾经写成 `json!({"success": true, "data": DesktopResponse})`，
> 而 `DesktopResponse` 自己也带同样三个字段 ⇒ 成功响应成了两层，
> 失败响应却只有一层。宿主只剥一层信封，于是模型看到的是「一个 success 套着一个 success」。
> 现在这条由 `src/automation/tests.rs` 的断言钉死。

失败时形状一样，只是 `success: false`、`error` 是人话字符串、`data` 为 `null`：

```json
{"success": false, "error": "参数解析失败: missing field `action`", "data": null}
```

### 退出码

| 码 | 含义 |
|---|---|
| 0 | 全部脚本无失败步骤（常驻模式读到 EOF 也退 0） |
| 1 | 脚本内容层面有失败步骤 |
| 2 | 参数或加载失败（参数非法、脚本文件读不了、usage 错误） |

多个脚本时取**最严重**的一档（2 > 1 > 0）；一个脚本失败**不中止**后续脚本。

---

## CLI 选项

全部选项都是 `key=value` 或开关，**手写解析、零依赖**（不引 clap）。

| 选项 | 说明 |
|---|---|
| `-script=<path>` | 脚本文件（JSONL）。**可重复**，按出现顺序依次执行 |
| `--id=<uuid>` | 隔离通道：派生隐藏桌面 tag 与 WebView2 profile 名。缺省用本进程 pid 派生 |
| `--desktop-tag=<tag>` | 显式覆盖派生的桌面 tag（优先于 `--id` 的派生结果） |
| `--cdp-port=<N>` | 外置浏览器调试端口基准。缺省 **9222**，被占用时顺延 |
| `--parent-pid=<pid>` | 等价于设 `COMPUTERUSE_PARENT_PID`（父进程保护闸据此保护该 pid） |
| `--json` | 每个脚本的结果输出成一行 JSON（NDJSON） |
| `--quiet` | 只出结果，不出进度与隔离上下文 |
| `-project-root=<path>` | 脚本步骤里 `capture` 截图的落盘根目录（缺省落到系统临时目录） |
| `-agent=<dir>` | agent 模式：命令队列工作目录（`in\` 命令 / `out\` 结果 / `in\stop` 退出） |
| `-app=<path>` | agent 模式：进循环**前**拉起的被测程序（agent 退出时杀掉） |
| `-setup-sandbox-reset` | 一次性注册沙箱容器栈恢复计划任务（必须管理员） |
| `-h` / `--help` | 印用法 |

取值两种写法都认：`--id=abc` 与 `--id abc`。

> `-project-root` 是**逐步骤覆盖**脚本里的 `capture` 落盘目录 ——
> 脚本文件常常是模型写的，不能让它自己挑落盘目录。

---

## 环境变量

| 变量 | 作用 |
|---|---|
| `MEMOC_ORT_DLL` | ONNX Runtime 动态库的绝对路径（文件本身，不是目录） |
| `MEMOC_ORT_MODELS` | OCR 模型目录（三个 .onnx 所在目录） |
| `MEMOC_OCR_PROFILE_DIR` | OCR 版式 profile 目录。缺省是 `<exeDir>/ocr_profiles` |
| `COMPUTERUSE_PARENT_PID` | 父进程守护：父进程消失时清理隐藏桌面与残留进程 |
| `MEMOCHAT_ISOLATION_LEVEL` | 隔离等级：`none`（缺省）/ `hidden_desktop`。大小写与连字符不敏感 |
| `MEMOCHAT_ECO_MODE` | 效率模式（EcoQoS + Idle 优先级）。设 `0` 关闭 |
| `RUN_ELEVATION_TEST` | 提权路径自测开关 |

> **为什么变量名里带 `MEMOC` / `MEMOCHAT`？**
> 它们是上游宿主定的名字，已经进了对外契约，改名会让在跑的宿主对不上。
> 这里保持原样，README 说明一下，免得看着莫名其妙。

**效率模式**默认是**开**的：sidecar 大部分时间在等宿主下发请求，Idle 优先级 + EcoQoS
能省电、降低对用户前台程序的干扰。代价是自动化操作会变慢 —— 觉得慢就设
`MEMOCHAT_ECO_MODE=0` 再重启。

---

## 能力清单（122 个 action）

动作名即线上协议的 `action` 字段值（snake_case）。
真值源是 `src/computeruse/automation/action.rs` 的 `DesktopAction` 枚举。

### 屏幕与输入（12）

`capture` `find` `find_all` `ocr_table` `click` `type` `key` `scroll` `drag` `move_mouse` `wait` `launch_app`

### 窗口管理（12）

`list_windows` `find_window` `get_active_window` `activate_window` `move_window` `resize_window` `minimize_window` `maximize_window` `restore_window` `close_window` `focus_window` `get_window_info`

### 屏幕（1）

`list_screens`

### UI 元素（5）

`ui_tree` `ui_text` `element_click` `element_find` `element_set_value`

- `ui_tree` 枚举目标窗口的 UI 元素树（对标 `get_app_state`）
- `ui_text` 取窗口里的**结构化文字**（UIA TextPattern / CDP DOM —— 不是 OCR）
- `element_find` 按可见文字（+可选角色）在最近一次 `ui_tree` 快照里做**语义定位**

### 断言（1）

`assert` —— 按 `assert_by`：`text` / `no_text` / `window` / `window_active` / `element`

### 进程与剪贴板（4）

`process_list` `process_stop` `clipboard_get` `clipboard_set`

### 录制回放（2）

`replay_resolve` `replay_verify`

### 脚本（1）

`run_script`

### 无感隔离（7）

`isolation_probe` `isolation_status` `isolation_launch` `isolation_list` `isolation_close` `isolation_sentinel_start` `isolation_sentinel_stop`

- `isolation_probe` 探测当前环境能不能用隐藏桌面（建一张 → 枚举 → 关掉，返回证据）
- `isolation_sentinel_start` / `_stop` 起一个哨兵：按周期采样**用户桌面**，
  用「前台窗口 / 光标 / 窗口总数基线」把「无感」变成**可验证**的结论

### Windows Sandbox 档（6）

`sandbox_launch` `sandbox_hide` `sandbox_show` `sandbox_status` `sandbox_send` `sandbox_reset`

> 这几个动作在**宿主侧**执行（需要 Windows Sandbox 与容器栈环境），
> sidecar 侧是协议对接面。

### 浏览器（71）

```
browser_navigate        browser_eval             browser_snapshot
browser_click           browser_type             browser_wait
browser_press           browser_query            browser_assert
browser_list_pages      browser_list_frames      browser_mock
browser_select          browser_reload           browser_back
browser_forward         browser_hover            browser_dbl_click
browser_scroll          browser_focus            browser_get_cookies
browser_set_cookie      browser_clear_cookies    browser_storage_get
browser_storage_set     browser_storage_clear    browser_viewport
browser_user_agent      browser_wait_request     browser_wait_response
browser_new_page        browser_close_page       browser_title
browser_url             browser_content          browser_wait_load
browser_keyboard_type   browser_screenshot       browser_upload
browser_set_download    browser_wait_url         browser_wait_function
browser_check           browser_uncheck          browser_clear
browser_dialog          browser_wait_popup       browser_dragto
browser_locator_count   browser_bounding_box     browser_get_attribute
browser_get_text        browser_get_value        browser_is_visible
browser_network_capture browser_console_capture  browser_page_error_capture
browser_set_content     browser_scroll_into_view browser_emulate_media
browser_set_geolocation browser_set_extra_headers browser_set_offline
browser_set_http_auth   browser_locator_evaluate browser_storage_state_save
browser_expect_download browser_emulate_device   browser_set_timezone
browser_set_locale      browser_tap
```

浏览器侧同时支持**内置 WebView** 与**外置 CDP**（Chrome DevTools Protocol）两条通道。

---

## 作为 lib 依赖

本 crate 既是可执行文件也是库。

```toml
[dependencies]
cu = { git = "https://github.com/parthur2/computeruse.git" }
```

```rust
use cu::computeruse::automation::{DesktopAutomation, DesktopRequest, encode_response};

let req: DesktopRequest = serde_json::from_value(serde_json::json!({
    "action": "capture"
}))?;
let response = encode_response(DesktopAutomation::execute(req));
// response 形状与线上协议一致：{"success", "error", "data"} —— 恰好一层
```

或者直接用门面函数：

```rust
let result = cu::handle_invoke("r_c_use", serde_json::json!({"action": "capture"}))?;
```

`handle_invoke` 与 stdio 服务循环走的是**同一个** `encode_response`，
所以返回值形状与线上完全一致。业务失败返回 `success: false` 的信封（调用方判
`success` 字段即可，不必分辨「传输错」与「业务错」）；只有参数解析失败才返回 `Err`
—— 那属于调用方自己的 bug。

> `cu::computeruse_schemas()` 是个**已废弃**的早期精简 schema（22 个 action），
> 早已与 `DesktopAction` 漂移，全仓没有调用点。**不要照它维护。**

---

## 配置口径

本 crate 里的配置管道目前是**死的**：`src/stubs.rs` 提供的是一个恒返回 `None` 的
`ConfigCatalog` 桩，所以 `DesktopAutomationConfig::from_system_config()` **恒等于
`default()`**。也就是说，跑这个仓库时生效的永远是内置默认值：

| 项 | 默认值 |
|---|---|
| `enabled` | `true` |
| `ocr_confidence_threshold` | `0.7` |
| `click_delay_ms` | `50` |
| `ui_max_depth` | `8` |
| `ui_max_nodes` | `500` |
| `ui_ocr_enabled` | `true` |
| `cdp_port` | `9222` |
| `script.max_iterations` | `1000` |
| `script.max_depth` | `10` |
| `script.timeout_ms` | `300000` |

要改这些，有两条路：

1. **改默认值** —— 在 `src/computeruse/script_engine/types.rs` 的
   `DesktopAutomationConfig::default()` 里改。
2. **接上真配置** —— 把 `src/stubs.rs` 里的 `ConfigCatalog` 换成真实现
   （读 `config/system.json` 的 `desktop.automation.*` 段），`from_system_config()`
   的读取逻辑原样就能用。

隔离等级是个例外：它**只能**从环境变量 `MEMOCHAT_ISOLATION_LEVEL` 或 CLI 入参取值，
不走配置管道。

---

## 测试与示例

### 跑测试

```bash
cargo test
```

本机（Windows 11 + 桌面会话）实测 **303 个用例全过**：

| 套件 | 用例数 | 结果 |
|---|---|---|
| `cargo test --lib`（各模块内联单测） | 279 | 全过 |
| `cargo test --test cli_mode` | 10 | 全过 |
| `cargo test --test hidden_desktop_isolation` | 11 | 全过 |
| `cargo test --test hidden_desktop_isolation_reap_sentinel_cdp` | 3 | 全过 |

测试分两层：

- **单元测试** —— 大量 `#[cfg(test)] mod tests` 就在各模块源码里。
  覆盖派分规则、参数解析、响应信封层数、OCR 版式解析、脚本引擎条件与变量等。
- **集成测试**（`tests/`）——
  - `cli_mode.rs`：**spawn 真的 exe**，验退出码、输出，以及「不带参数 ⇒ 仍是 stdio 循环」这条不变式。
    这一层的风险全在**进程边界**上（参数有没有被 `main` 看见、退出码有没有真的传给 shell），
    lib 单测里都是假的，所以必须真跑。
  - `hidden_desktop_isolation.rs` /
    `hidden_desktop_isolation_reap_sentinel_cdp.rs`：隐藏桌面真机验收 ——
    在隐藏桌面上起记事本、`EnumDesktopWindows` 枚举到它、**用户桌面零变化**；
    还有残留清理的负向对照（清理绝不能吃掉别人的进程）、无感哨兵、CDP 拉起浏览器。
    判据刻意用「用户桌面基线比对」（前台 hwnd / 光标 / 窗口总数）而不是「看起来没弹窗」。
    两个文件都是 `#![cfg(target_os = "windows")]`。

> 这两个隐藏桌面套件会真的拉起窗口、写临时文件，需要一个**有桌面会话的 Windows 环境**。
> 在无会话的容器 / CI 里，相关用例会因找不到记事本或浏览器而**跳过**（helper 里叫
> `notepad_or_skip` / `browser_or_skip`），不是判你错，但覆盖面会变小。
>
> 这也是本仓 **Windows 优先**的原因：核心能力（UIA、隐藏桌面、剪贴板、真实截图）都绑在 Win32 上。

### OCR 抽样对拍

`examples/ocr_dump.rs` 是换模型 / 换引擎后的对拍工具，输出单行 JSON，可与基线逐格比对：

```bash
cargo run --release --example ocr_dump -- table  <图片> [profile]
cargo run --release --example ocr_dump -- blocks <图片>
cargo run --release --example ocr_dump -- det    <图片>
cargo run --release --example ocr_dump -- crops  <图片> <裁剪输出目录>
```

`table` 模式会读 OCR 版式 profile。仓库里带了一个样例：
[`profiles/lab_report.json`](profiles/lab_report.json) —— 双栏检验报告单
（左栏生化 / 右栏血常规，6 列 = 项目代码 / 项目名称 / 结果 / 参考范围 / 单位 / 方法学），
列边界按这份单子的版式固定，行中线由检测块聚类得出。

用法：把 `profiles/` 拷到 `<exeDir>/ocr_profiles/`，或设 `MEMOC_OCR_PROFILE_DIR=profiles`。

---

## 目录结构

```
.
├── Cargo.toml            # crate 定义（bin = memoc_cu，lib = cu）
├── Cargo.lock
├── rust-toolchain.toml   # 锁定 1.97.1
├── .cargo/config.toml    # 静态 CRT
├── assets/
│   └── onnxruntime/      # 下载指向标记（不进库的二进制都在这指路）
│       ├── README.md
│       └── manifest.json
├── examples/
│   └── ocr_dump.rs       # OCR 抽样对拍工具
├── profiles/
│   └── lab_report.json   # OCR 版式 profile 样例
├── src/
│   ├── main.rs           # 进程入口：派分 + stdio 服务循环
│   ├── lib.rs            # 库门面（handle_invoke 等）
│   ├── cli/              # 参数面 / 执行流 / 脚本文件 / agent 队列
│   ├── computeruse/      # 桌面自动化本体
│   │   ├── automation/   # action 枚举 + 类型 + 各动作实现
│   │   ├── ocr/          # ONNX 引擎 / 检测 / 识别 / 表格 / 版式
│   │   ├── browser/      # 内置 WebView + 外置 CDP
│   │   ├── hidden_desktop/  # 隐藏桌面 + 哨兵 + 隔离等级
│   │   ├── script_engine/   # 脚本引擎（条件 / 变量 / 流程）
│   │   └── search/       # 全文搜索（ripgrep 内核）
│   ├── security.rs       # 路径安全
│   └── stubs.rs          # 宿主模块的桩实现（见「配置口径」）
└── tests/                # 集成测试（真机 spawn / 隐藏桌面验收）
```

---

## 与 memoc 的关系

这个 crate 是从 **[memoc](https://github.com/parthur2/memoc)**（桌面 AI Agent 客户端）
里拆出来的**桌面自动化引擎**，原样发布成独立仓库。

- **memoc 里怎么用**：memoc 把 `memoc_cu.exe` 作为 sidecar 拉起，
  用 NDJSON over stdio 逐条下发 `r_c_use` 请求。宿主侧还有一层 C++ 胶水
  （`src/agent/infra/tool/builtin/computer_use`），它依赖 memoc 内部框架，
  **留在 memoc 仓**，没有搬进本仓 —— 那一层是 memoc 的胶水，不是引擎本身。
- **本仓是纯 Rust crate**，没有 memoc 的依赖，可以单独拿去用。
- 源码里仍有一些「宿主」相关的注释（说明这个 sidecar 是给谁用的），
  那些是架构说明，不是失效引用。

**约定与上游的差异**（本仓为独立发布做的修正）：

| 位置 | 改动 | 原因 |
|---|---|---|
| `Cargo.toml` | `description` 改成独立库口径 | 原描述写的是「memoc 桌面自动化 sidecar」 |
| `src/lib.rs` | 编译产物名 `cu.exe` → `memoc_cu.exe` | 与 `[[bin]]` 的真实名字对齐 |
| `src/cli/args.rs` | `--help` 里的程序名 `cu` → `memoc_cu` | 同上 |
| `src/computeruse/ocr/engine.rs` | 缺库报错里的「重跑 `scripts/buildall.bat`」→ 指向 `assets/onnxruntime/README.md` | 本仓没有那个脚本 |

---

## 许可

本 crate 按 **[Apache License 2.0](LICENSE)** 授权 —— **免费、可商用**：可自由使用、修改、
再分发，也可以当依赖嵌进闭源产品。Apache-2.0 只要求保留版权与许可声明、标注改动，
没有 copyleft 传染，也没有商业使用限制。

- 许可全文：[`LICENSE`](LICENSE)（Apache-2.0 官方原文）
- 第三方归属：[`NOTICE`](NOTICE)
- `Cargo.toml` 里 `license = "Apache-2.0"`。`publish = false` 只表示**不发到 crates.io**
  （当依赖用请走 git 依赖：`cu = { git = "https://github.com/parthur2/computeruse.git" }`），
  不影响授权本身
- OCR 运行时与模型（ONNX Runtime / PP-OCRv3，**不入库**，只给下载指向）的来源与许可见
  [`assets/onnxruntime/README.md`](assets/onnxruntime/README.md)
