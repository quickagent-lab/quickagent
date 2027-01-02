<p align="center">
  <img src="docs/assets/quickagent-cover.svg" alt="QuickAgent — Think. Code. Do." width="100%">
</p>

<p align="center">
  <img src="desktop-iced/assets/icons/icon.png" alt="QuickAgent Logo" width="72" height="72">
</p>

<h1 align="center">QuickAgent</h1>

<p align="center">
  <strong>纯 Rust 零 Electron 本地 AI Agent 桌面工作台 &amp; 可嵌入 Agent 底座 —— 快、省 Token、支持按角色裁剪权限。</strong><br/>
  既可作为轻量原生全能 AI 工作台使用，也可<strong>反向将 QuickAgent 内核直接嵌入你自己的 Web / 桌面业务软件</strong>（如 AI PPT、医疗影像工作站），按用户角色精细控制 Agent 功能与工具权限。底层搭载可挂起 Rust JS/TS 虚拟机（<strong>实测 99.6%+ KV-Cache 命中率</strong>）。
</p>

<p align="center">
  <a href="README.md">English</a> ·
  <a href="README.zh-CN.md"><strong>简体中文</strong></a> ·
  <a href="https://github.com/quickagent-lab/quickagent/releases/latest"><strong>⬇ 下载安装包（Win / macOS / Linux）</strong></a> ·
  <a href="docs/architecture-v2.md">架构设计 v2</a> ·
  <a href="docs/desktop-packaging.md">打包说明</a>
</p>

<p align="center">
  <img alt="Rust" src="https://img.shields.io/badge/Rust-610k%2B%20LOC-orange?logo=rust">
  <img alt="Desktop" src="https://img.shields.io/badge/Desktop-iced%200.14%20%C2%B7%20Zero%20Electron-0ea5b7">
  <img alt="Runtime" src="https://img.shields.io/badge/Runtime-Resumable%20Rust%20JS%2FTS%20VM-10b981">
  <img alt="Memory" src="https://img.shields.io/badge/Memory-Blueprint%20KG%20%2B%20HermitCrab-f59e0b">
  <img alt="Models" src="https://img.shields.io/badge/Models-DeepSeek%20%C2%B7%20Claude%20%C2%B7%20OpenAI%20%C2%B7%20Ollama-6366f1">
  <img alt="License" src="https://img.shields.io/badge/License-Apache--2.0-22c55e">
</p>

> **个人与团队日常直接使用完全免费** —— 下载 Windows / macOS / Linux 预编译安装包，填入你自己的 API Key（DeepSeek / Claude / OpenAI / Ollama / 内网模型），30 秒即可上手。

<h3 align="center">🎬 60 秒官方演示片 — 思考 · 编程 · 3D 建模 · 绘画 · 复古街机（100% Rust）</h3>

https://github.com/user-attachments/assets/84df99ef-478b-4878-b971-283a52ba0b6a

<p align="center">
  <img src="docs/assets/showcase/hero-overview.png" alt="QuickAgent 纯 Rust 原生桌面工作台 — 双脑观察者、任务计划与原子级 Diff" width="100%">
</p>

---

## 双向挂载：不止把插件装进 Agent，更能把 Agent 挂进你的业务软件

市面上绝大多数 AI 工具都是单向的——逼着用户迁进它的客户端，且权限一刀切。**QuickAgent 从架构底层支持「双向挂载」**：插件不一定非要挂在 QuickAgent 里，**QuickAgent 也可以反过来作为可裁剪的 AI 引擎，直接挂载到你自己的业务应用中**。

| 挂载方向 | 架构模式 | 工作方式 | 适用场景 |
| --- | --- | --- | --- |
| **正向挂载（插件 → Agent）** | `你的插件 ──▶ QuickAgent` | 把自研 Studio、MCP 服务或 CLI/HTTP 工具接入 QuickAgent 原生桌面工作台（`iced 0.14`）。 | 研发团队与效率用户：一站式使用代码 / Office / 数据库 / SSH / 3D / 内网协作 Hub。 |
| **反向嵌入（Agent → 业务应用）** | `QuickAgent 内核 ──▶ 你的 Web / 桌面软件` | 完整保留你自己的产品品牌、前端界面与用户体系，通过 HTTP/SSE/MCP 内核或共享侧边 AI 组件（`qa-iced-ai-dock`）接入，并**按角色按需勾选开放的 Agent 功能与工具权限**。 | **B 端业务系统与垂直 AI 产品**（AI PPT、公文写作、CAD、医疗影像等）：零门槛获得强编排 Agent，同时彻底隔离 Shell 与文件系统越权风险。 |

### 标杆示例：灵犀 AI 工作站（AI PPT）—— 把 Agent 嵌进业务系统并按角色裁剪权限

下图是已落地的 **AI PPT 与 Word 创作平台（灵犀 AI 工作站）**，直接将 QuickAgent 内核与零外部依赖原生 Office 引擎 [`quickoffice`](https://github.com/quickagent-lab/quickoffice) 反向挂载到独立 Web 应用中：

- **保留原生业务体验**：用户全程在自己的「创建 PPT / 模板制作 / 历史会话 / Word 管理」界面内创作，无需跳转或暴露开发工具。
- **精细化角色权限裁剪（见左下角红框角色切换）**：
  - **普通用户角色**：仅开放 **PPT / Word 生成、多格式文档解析（图片 / PDF / DOCX / TXT / MD）与模板套用**等安全能力，默认禁用 Shell 命令、代码读写与本地文件访问。
  - **超级管理员**：在同一内核上按需解锁模板研发、模型中心配置与高级编排权限。
- **Web 与原生桌面双端通用**：同一套嵌入式 Agent 底座既支撑了 **灵犀 AI 工作站（Web AI PPT）**，也支撑了纯 Rust 原生医学影像客户端 [**QuickDICOM**](https://github.com/quickagent-lab/quickdicom)（直接复用 `qa-iced-ai-dock` 侧边 AI 面板）。

<p align="center">
  <img src="docs/assets/showcase/embed-ai-ppt.jpg" alt="灵犀AI工作站（AI PPT）— 将 QuickAgent 反向嵌入业务软件并按角色裁剪 Agent 权限（超级管理员 / 普通用户角色）" width="100%">
</p>

---

## 为什么选择 QuickAgent？

大多数 AI 编程工具至今仍是**臃肿的 Electron 聊天套壳**：读一个文件调一次模型、把几百行终端噪音直接塞进上下文、用静态 Markdown 当“记忆”。

**QuickAgent** 用 **100% 纯 Rust** 从底层重构，围绕四大核心突破打造（并附带高性能原生插件生态实证）：

1. **Context-as-Code v2 — 可挂起 Rust JS/TS 虚拟机 + 事件驱动零轮询编译** — 不再一来一回碎片化调几十轮 JSON 工具，AI 直接编写现代 JavaScript / TypeScript（`Promise.all` 真并发、`async/await`、`@virtual` 隔离并发子帧）在自研 `qa-agent-vm`（SWC TS 前端、真 Ephemeron GC、O(1) 槽位与大对象索引、编译 LRU 缓存、实例级内存上限）中一口气编排。大文件以懒加载 `ResourceHandle` 驻留 VM 内存，长编译通过 OS 退出事件回调自动唤醒（零 `write_stdin` 轮询），不可变前缀实测 **KV-Cache 命中率高达 99.6%+**。
2. **超越 `/goal` 的双脑自主观察者与外部大脑 MCP 桥接** — 独立只读观察者常驻 Rust 内核（SQLite 持久化，关窗/切端不丢状态），穿透查看运行中终端尾部与完整 `user_instructions` 时间线（最新指令自动覆盖旧约束），零 Token 静默看门狗自动抓死等并触发 `stop_and_continue` 纠偏。同时支持 **External-Brain 双向 MCP 桥接**，把 Antigravity 等外部大脑零主模型配额直接挂载进侧边栏。
3. **寄居蟹代码向量底座 ⇄ 可执行蓝图知识图谱（HermitCrab × Blueprint CodeKG）** — 告别死文本 `MEMORY.md` 与笨重 Python 向量库，进程内双层协同：
   - **底层 · 寄居蟹（`qa-hermitcrab`）**：纯 Rust、纯 CPU、零 Python 的几何向量与因果记忆引擎（SQLite WAL），直接向量化**全仓 100% 源码符号（实时 `file:Lstart-Lend` 行号）**及工作/碎聊天记忆，支持稀疏 `ReLU²` 多跳召回、**主动极性冲突拦截**与本地小模型老师异步补课。
   - **顶层 · 蓝图 CodeKG**：用**可执行 JS 类**（`.quickagent/blueprint/modules/**/*.js`）承载架构契约与避坑手册，在 **UE 风格交互式画布**中可视化编辑，并挂载为 `bp.<namespace>.<Class>` SDK，与底层代码向量双向绑定、自动上报盲区自愈。
4. **零 Electron 纯 Rust 原生研发与办公工作台（`iced 0.14`）** — 一个轻量原生桌面客户端无缝融合对话、原生代码编辑器（`qa-editor-core`，支持 IDEA 风格文件树自动定位）、LSP（`qa-lsp`）、终端（`qa-terminal`）、Git 提交图谱、库-码联合诊治图、SSH/SFTP、**零外部依赖 Office 全家桶**（Word + Typst PDF / Excel / PPT / PDF / Markdown）以及**内网团队协作 Hub**（IM 群聊、80 款专属表情包、语音/共享协作与引用主会话）。
5. **原生插件生态实证（验证纯 Rust 宿主性能天花板）** — 同一套原生插件宿主上还跑着 **纯 Rust 3D Studio + WGSL GPU 路径追踪**（`quick3d`，13 种语义选择器 + BVH 几何体检）、**矢量绘图设计台**、**16-bit 医疗 DICOM 3D 工作台**（`quickdicom`），乃至 **60fps 三核复古游戏机（FC/GBA/FBNeo · 1P~4P 联机）**——全链路零 Electron、零 Blender、零 LibreOffice。

---

## 内置工作台与原生 Studio 矩阵

在 QuickAgent 里，每个专业领域都是一个**人类与 AI 可同屏实时协作的原生 Studio**：

| 分类 | 内置工作台与 Studio | 核心能力 |
| --- | --- | --- |
| **3D 与创意设计** | **3D Studio**（`qa-3d-core`, `qa-3d-renderer`）<br/>**Design Studio**（`qa-plugin-design`） | 纯 Rust 建模（布尔、倒角、旋转成形、弯曲/锥化、Catmull-Clark、**13 种语义选面/选边选择器**）、**BVH 整场体检与装配接触图**、节点图、骨骼、物理、时间轴、WGSL GPU 路径追踪与去噪；交互式矢量与插画设计工作台。 |
| **记忆与自主架构** | **寄居蟹向量底座**（`qa-hermitcrab`）<br/>**蓝图知识图谱**（`blueprint`）<br/>**内核观察者**（`observer_daemon`） | 底层纯 CPU 全仓代码符号向量（实时 `file:Lstart-Lend` 行号）+ SQLite 工作/碎聊天记忆 + 本地老师模型异步补课；顶层 UE 风格交互式蓝图画布 + 可执行 JS 知识类 + 双向向量绑定与盲区自愈；双脑自主监工。 |
| **研发与基础设施** | **原生编辑器 + LSP + 终端**<br/>**Git 工作台** · **数据库工作台** · **SSH 工作台** | Rust/TS/Go/Python 四语言符号与调用流索引；提交图谱与暂存管理；**库-码联合血缘与脏数据诊治图**（自动定位漂移表、僵尸列与源码精确行号）；带实时环形缓冲、SFTP 与静默超时兜底的 SSH 运维。 |
| **Office 与文档套件** | **Word** · **Excel** · **PowerPoint** · **PDF** · **Markdown** | **100% 自研原生 Office 套件（零 LibreOffice / 零 MS Office 依赖）**——涵盖 Word 上下文表格栏与 **Typst 一键排版 PDF**、Excel 格式刷/实时公式/条件色阶/视图控制、PPT 参考线/均分/SVG 直编原生幻灯片、PDF 单页/连续/双页/护眼阅读与批注，与 AI 实时同屏协作。 |
| **垂直领域与宿主性能实证** | **医疗影像工作台**（`qa-plugin-medical`）<br/>**三核复古游戏机**（`qa-plugin-nes`）<br/>**开放插件与 JS-VM 生态** | 证明纯 Rust 原生插件宿主的性能上限：16-bit HU 专业医疗 DICOM 影像工作台、内置 **60fps 纯 Rust 三核复古游戏机（FC 红白机 + GBA 掌机 + FBNeo 街机 · xBRZ 4× · 1P~4P 联机与手机网页手柄）**，以及开放插件/MCP 与可复用 Rust JS-VM（`qa-agent-vm`）生态——已被社区热门项目 [**卖鱼佬 CAD（`maiyulao-cad`）**](https://github.com/daugf2527/maiyulao-cad) 采用。 |

### 界面实拍预览

| 3D Studio（纯 Rust WGSL PBR 与 GPU 路径追踪） | 蓝图知识图谱（UE 风格交互式画布） |
| :---: | :---: |
| ![3D Studio](docs/assets/showcase/studio-3d.png) | ![蓝图工作台](docs/assets/showcase/workbench-blueprint.png) |
| **库-码联合体检与脏数据诊治图** | **11 合 1 原生创作台矩阵** |
| ![库码诊治图](docs/assets/showcase/studio-db-diagnosis.png) | ![创作台矩阵](docs/assets/showcase/studio-office.png) |
| **Word 文档工作台（上下文表格工具 · 动态目录 · Typst PDF）** | **Excel 表格工作台（格式刷 · 实时公式 · 条件色阶与视图）** |
| ![Word 文档工作台](docs/assets/showcase/studio-word.png) | ![Excel 表格工作台](docs/assets/showcase/studio-excel.png) |
| **PPT 演示工作台（参考线 · 等距均分 · SVG 直编原生形状）** | **PDF 阅读与批注工作台（单页 / 连续 / 双页 · 护眼模式）** |
| ![PPT 演示工作台](docs/assets/showcase/studio-ppt.png) | ![PDF 阅读与批注工作台](docs/assets/showcase/studio-pdf.png) |
| **Git 研发工作台与提交图谱** | **AI SSH 远程终端与 SFTP 浏览器** |
| ![Git 工作台](docs/assets/showcase/workbench-dev.png) | ![SSH 工作台](docs/assets/showcase/workbench-ssh.png) |
| **Design Studio（矢量与插画设计台）** | **原生宿主实证：60fps 纯 Rust 三核复古游戏机** |
| ![Design Studio](docs/assets/showcase/studio-design.png) | ![复古游戏机](docs/assets/showcase/studio-nes.png) |

---

## 全面对比：QuickAgent 每一项核心能力胜在哪里？

| 核心维度 | 传统 AI Agent 与工具链 | QuickAgent（100% Rust AI 原生桌面工作台） |
| --- | --- | --- |
| **自主任务循环** | **常规 `/goal` 单 Agent 循环**：在被污染的长上下文里“自己审自己”，易陷思维隧道、干等卡死命令或拿旧轮约束误判 | **超越 `/goal` 的双脑内核观察者**：独立只读观察者常驻 Rust 内核（SQLite 持久化）；穿透查看 `in_flight_tools` 实时终端尾部与完整 `user_instructions` 时间线；零 Token 静默看门狗 + 自动 `stop_and_continue` 纠偏续跑 |
| **长期记忆与知识** | **死文本 `MEMORY.md` 或外挂 Python/向量库 RAG**：仅存死片段、部署笨重、Softmax 平均稀释，且会把矛盾的新旧规则一起喂给模型 | **寄居蟹代码向量底座 ⇄ 可执行蓝图 CodeKG**：进程内纯 CPU 向量底座全覆盖 **100% 源码符号（实时行号）+ SQLite 工作/碎聊天记忆**，稀疏 `ReLU²` 多跳召回 + **主动极性冲突拦截** + 本地老师模型异步补课；顶层**可执行 JS 类**（`bp.<ns>.<Class>`）与底层向量双向绑定并自动上报蓝图盲区 |
| **工具编排与成本** | **一来一回 JSON 调工具**：步数碎、整文件与 500 行构建噪音直塞上下文、反复击穿 KV-Cache、Token 账单暴涨 | **Context-as-Code v2（可挂起 Rust JS-VM）**：用现代 JS（`Promise.all`、`@virtual` 隔离并发帧）一口气编排，I/O 与审批断点快照到 SQLite 不重放，懒加载 `ResourceHandle` + 不可变前缀 → **实测 99.6%+ KV-Cache 命中率** |
| **桌面架构与性能** | **臃肿的 Electron / 网页套壳**：内存占用高、启动慢，聊天、编辑器、终端与各业务工具割裂在不同页面 | **零 Electron 纯 Rust 原生桌面（`iced 0.14`）**：单一原生工作台无缝融合对话、原生代码编辑器（`qa-editor-core`）、LSP（`qa-lsp`）、终端（`qa-terminal`）与全套专业 Studio |
| **3D 建模与渲染** | **写脆弱 `bpy` 脚本调 ~1 GB Blender，或纯无头 CLI**：缺少同屏实时视口、GPU 路径追踪、骨骼与物理协同编辑 | **内置纯 Rust 3D Studio（零 Blender 依赖）**：原生实时 PBR 视口 + **WGSL GPU 路径追踪与去噪**、**13 种语义选面/选边选择器**（`select_semantic`）、**BVH 整场几何体检与装配接触图**（`lint_scene`）、布尔/倒角/细分/变形器、节点图、时间轴、骨骼与物理，人与 AI 同屏实时共创 |
| **Office 与文档** | **依赖 LibreOffice / MS Office / Python 脚本**，或只吐残缺 Markdown，排版全毁 | **100% 自研原生 Office 套件（零 LibreOffice / 零 MS Office）**：免装任何外部办公软件，直接结构化读写并实时可视化预览 **Word / Excel / PPT / PDF / Markdown** |
| **运维安全与扩展上限** | **裸 Shell 拼命令 + 弱文本插件**：SSH 容易静默死等、缺原子撤销，插件只能做简单文本工具 | **69 个强类型宿主工具 + JS-VM 边界与高性能原生插件宿主**：跨文件原子 `apply_edits` 与按轮撤销、能力入口与目录/密钥校验、**库-码联合诊治图**、SSH 实时环形缓冲与 `idle_timeout_secs` 兜底、医疗影像、**60fps 三核复古游戏机（FC/GBA/FBNeo）**与 External-Brain 外部大脑桥接 |

---

## 核心原理解析：Context-as-Code v2

在这里，AI 不再被几十个碎片化 JSON 工具调用绑住手脚，而是在可挂起 Rust JS 虚拟机里直接写出干净的现代 JavaScript 编排整段工作流：

```js
// 一段代码并发读多文件、懒加载切片、结构化校验，零碎片往返
await plan.set({ steps: [
  { id: "inspect", title: "排查模块引用", status: "in_progress" },
  { id: "verify",  title: "运行结构化校验", status: "pending" },
]});

const [a, b] = await Promise.all([
  io.promises.read({ path: "src/tools/tool_registry.rs" }),
  io.promises.read({ path: "src/runtime/single_agent.rs" }),
]);
a.grep(/ToolSpec/); // 懒加载 ResourceHandle，按需切片绝不把整文件糊进上下文

const check = await verify.check({ include_tests: true });
({ ok: check.ok, errors: check.diagnostics });
```

### 为 KV-Cache 经济性而生（实测 99.6%+ 缓存命中）
- **不可变前缀 + 单步临时观察区（`EPHEMERAL_PEEK`）**：历史步骤严格 Append-Only，细看内容只出现在末尾单步窗口，多轮迭代前缀字节级稳定。
- **空闲 TTL 经济软折**：仅在服务端短时缓存自然过期后才折叠旧轮次，绝不在热缓存期破坏前缀。
- **双协议原生网关**：同时支持 OpenAI Responses API（加密 reasoning 跨步回放）与 Anthropic Messages API（滑动 4 断点 `cache_control` 与人民币/美元实时计费）。
- **69 个强类型宿主工具**：`io.*`（支持跨文件原子预检与回滚的 `apply_edits`）、`verify.*`（Rust/TS/Go/Python 纯 `argv` 结构化诊断）、`browser.*` + `vision.*`（CDP 视觉闭环）、`git.*`、`plan.*`、`code_index.*` 与 `blueprint.*`。
- **真实外部项目实战验证**：QuickAgent 自研的纯 Rust JS 虚拟机（`qa-agent-vm`）也已被社区开源项目 [**卖鱼佬 CAD（`maiyulao-cad`）**](https://github.com/daugf2527/maiyulao-cad) 采用，用于驱动 AI 化纯 Rust CAD 工作流。

---

## 真实自举工程实战记录

以下均为 QuickAgent **自己开发、重构并验收自己代码库**的真实运行数据（非合成基准）：

| 实战任务 | 使用模型 | 规模与耗时 | 缓存与实付成本 | 结果 |
| --- | --- | --- | --- | --- |
| **10.9 万行 Rust 三阶段自重构**<br/>（`ToolRegistry` + 四大门面 + 7 域归位） | `gpt-6.2-sol` | 3 轮 · 34.7 分钟 · 93 步 · 968 次工具调用 | **94.6%–95.3%** 命中<br/>总计 **\$3.10 USD** | 根目录 75 → 1 文件、**1,124/1,124** 单测全绿、**0 告警** |
| **多阶段工具库全栈建设**<br/>（`browser` + `verify` + `plan` + `git` + `apply_edits`） | `gpt-6.2-sol` | 37.0 分钟 · 121 步 · 450 次工具调用 | **94.0%** 命中<br/>总计 **\$3.95 USD** | 净增 2,665 行前后端代码、1,117 单测全绿、亮/暗双主题 Chrome 视觉验收通过 |
| **全栈功能开发 + 死代码清理 + UI 打磨**<br/>（附件链路、`vision.register_image`、清理 1,429 行死代码） | `deepseek-flash` | 2 小时连续实战 · 363 次请求 · 4,962 万 tokens | 稳态 **99.58%–99.83%** 命中<br/>总计 **¥2.12 CNY** | 前后端单测全绿、编译器告警 58 → 0、2 轮视觉自审收敛 |

> *说明：上表中的模型名称（如 `gpt-6.2-sol`、`deepseek-flash`）为对应实战期间本地 QuickAgent 网关中实际配置的模型路由别名。*

---

## 支持的模型提供商（云端 & 本地推理）

QuickAgent 开箱即支持云端 API 与本地私有化模型，并在 **「设置 → 专用模型」** 中支持为 **主会话、子代理、蓝图归档、观察者、寄居蟹老师模型** 分别指定独立路由：
- **云端协议**：原生支持 OpenAI Responses / Chat Completions 协议、Anthropic Messages 协议（含滑动 4 断点 Prompt Caching）、DeepSeek 以及任意 OpenAI 兼容网关。
- **本地私有部署**：兼容 Ollama、vLLM、LM Studio、llama.cpp 或内网推理服务（例如自部署 Qwen4 / DeepSeek 等，支持免 API Key 的 HTTP 内网服务）。
- **外部大脑桥接**：支持将 Antigravity 等外部 MCP 智能体以零主模型配额直接挂载至 QuickAgent 侧边栏（`qa_ext_*`），共享 JS-VM、蓝图归档与观察者。

---

## 快速开始

### 方式一：直接下载预编译安装包（推荐）

前往 [GitHub Releases](https://github.com/quickagent-lab/quickagent/releases) 下载对应平台安装包：Windows（`.exe` / `.zip`）、macOS（`.dmg`）、Linux（`.deb` / `.tar.gz`）。

### 方式二：从源码运行纯 Rust 原生桌面端（`desktop-iced`）

需要 Rust 工具链（`edition 2024`）及至少 20 GiB 可用磁盘空间。

```bash
# 运行原生 iced 桌面应用
cargo run --manifest-path desktop-iced/Cargo.toml --bin quickagent-iced --release

# 可选：开启实验性「寄居蟹」纯 CPU 几何记忆引擎
cargo run --manifest-path desktop-iced/Cargo.toml --bin quickagent-iced --release --features experimental-smart-search
```

### 方式三：构建三平台安装包

详细依赖见 [docs/desktop-packaging.md](docs/desktop-packaging.md)（如需打包 Office 插件资源，先运行 `scripts/bundle-all-plugins.*`）：

```bash
# macOS (.dmg) / Linux (.tar.gz + .deb)
./package.sh                 # 加 --smart-search 启用寄居蟹记忆引擎

# Windows (Inno Setup .exe + 便携 .zip)
.\package.cmd                # 加 -IncludeSmartSearch 启用寄居蟹记忆引擎
```

### 方式四：运行服务端 + Web 工作台

```bash
npm --prefix frontend ci
npm --prefix frontend run build
cargo run --release --bin codex-workspace-mcp
```

浏览器打开 **http://127.0.0.1:41201/agent**，在右上角设置页配置模型提供商与 API Key 即可开始使用。

<details>
<summary><strong>常用环境变量与测试命令</strong></summary>

| 环境变量 | 默认值 | 说明 |
| --- | --- | --- |
| `WORKSPACE_ROOT` | 当前启动目录 | 默认任务工作区根目录 |
| `AGENT_BIND` | `127.0.0.1:41201` | Web 工作台与 Agent HTTP/SSE 监听地址 |
| `MCP_BIND` | `127.0.0.1:41200` | MCP 服务监听地址（路径 `/mcp`） |
| `GROW_CONFIG_DIR` | `~/.config/grow` | 本地模型路由、密钥与生成参数配置目录 |
| `AGENT_WEB_DIR` | `frontend/dist` | 前端静态产物目录 |

```bash
# 后端单测
cargo check --bin codex-workspace-mcp --tests
cargo test --lib -- --test-threads=2

# 原生桌面端编译检查
cargo check --manifest-path desktop-iced/Cargo.toml --tests
```

</details>

---

## 代码仓库全景（约 61.1 万行 Rust）

```text
quickAgent/
├── desktop-iced/           # 纯 Rust 原生桌面端（iced 0.14，~35.5 万行）+ 原生编辑器/LSP/终端/Office 子 crate
├── src/                    # Agent 核心后端（~15.2 万行）：runtime / context / tools(69) / model / media / server
├── crates/
│   ├── qa-agent-vm/        # 可挂起、可快照 Rust JS 虚拟机（~3.0 万行，SWC 解析前端）
│   ├── qa-plugin-design/   # 原生绘图与设计 Studio（~1.27 万行）
│   ├── qa-code-index/      # Rust / TS / Go / Python 四语言符号与调用流索引（~1.12 万行）
│   ├── qa-plugin-nes/      # 纯 Rust 60fps 三核复古游戏机 Studio（FC/GBA/FBNeo · ~0.95 万行）
│   ├── qa-plugin-medical/  # 医疗影像 Studio（~0.56 万行）
│   ├── qa-hermitcrab/      # 寄居蟹：进程内纯 CPU 代码向量底座与因果记忆引擎（~0.49 万行）
│   └── qa-plugin-ssh/      # 带实时环形缓冲与静默超时兜底的 SSH 工作台（~0.33 万行）
├── bundled_plugins/        # Word / Excel / PPT / PDF / Markdown / DB 工作台插件包
└── quickagent-bridge/      # 原生桌面端与核心运行时桥接层
```

> **独立开源垂类引擎与伴生应用（互相导流、主仓按 Cargo Git tag 引用）**：
> - **3D 建模与 WGSL GPU 光追引擎**（`qa-3d-core` + `qa-3d-renderer`）：独立 Apache-2.0 仓库与 MCP/CLI/JS-VM 插件 [**quickagent-lab/quick3d**](https://github.com/quickagent-lab/quick3d)。
> - **零依赖办公文档引擎**（`rust-docx` / `excel-editor-engine` / `rust-pptx` / `rust-pdf`）：独立 Apache-2.0 仓库与 MCP/CLI/JS-VM 插件 [**quickagent-lab/quickoffice**](https://github.com/quickagent-lab/quickoffice)。
> - **临床 3D 医疗影像工作台（`QuickDICOM`）**：独立纯 Rust DICOM 3D 重建与 Mini QuickAgent 报告工作室 [**quickagent-lab/quickdicom**](https://github.com/quickagent-lab/quickdicom)。

---

## 权限边界与安全说明

QuickAgent 依靠**纯 Rust JS-VM 执行边界 + 强类型宿主工具入口校验 + 审批机制**保障安全，不依赖外部 OS 沙箱（`bwrap` 已退场）：
- **桌面端三档交互权限**：`执行前询问（Ask）`、`自动审批（AutoReview）` 与 `完全权限（FullAccess）`；内核内部同时保留只读观察者（`ReadOnly`）与后台蓝图归档（`WorkspaceWrite`）等受限子任务角色。
- **托管文件保护与无损撤销**：所有原生写、重命名、原子批量编辑与删除操作均记录至 `workspace_changes`，支持按轮次一键撤销，并禁止越界触碰工作区外路径、密钥文件及 `.git` 内部。
- **跨平台命令边界**：Windows / Linux / macOS 均优先使用受控内置宿主库（`io` / `verify` / `git` / `browser`），外置命令走会话审批、目录边界与宿主环境变量/控制端口隔离。

---

## 文档导航

- [**架构设计文档 v2**](docs/architecture-v2.md) — Context-as-Code v2、7 大领域分层、四大门面类与 `ToolRegistry`
- [流程语言手册](docs/agent-program.md) — JS-VM 语法范围、`@virtual` / `@module` 与宿主库契约
- [Agent 设计指南](docs/agent-design-guide.md) — 完整设计原则与演进细则
- [桌面端打包说明](docs/desktop-packaging.md) — Windows / macOS / Linux 三平台安装包构建
- [技能插件包接口](docs/skill_packages.md) — 外部 Studio 与自定义宿主库扩展方式
- [麒麟 ARM64 工具环境](docs/kylin-arm64-environment.md) — 国产化 ARM64 Docker 工具链与部署说明

---

## 演进路线与参与贡献

- **近期重点**：支持各垂直工作台（AI 3D 建模工厂、蓝图 × 寄居蟹记忆引擎）模块化独立打包分发、深化 3D 雕刻与 UV 流程，以及多端/云端工作区协同。
- **参与贡献**：欢迎提交 Issue、创意插件建议与 PR！提交代码前请跑通对应 `cargo test` 并确保 `desktop-iced/src/` 下单文件严格小于 2,000 行。如果 QuickAgent 对你有帮助，欢迎点一颗 ⭐ 支持！

---

## 致谢

QuickAgent 的架构演进、测试体系与界面打磨在 **Google Gemini（Antigravity）**、**DeepSeek**、**OpenAI Codex** 与 **Claude** 的协同辅助下完成，完整演进脉络均保存在 Git 提交记录中。

---

## 开源协议

**Copyright © 2026 [hahaliangchen](https://github.com/hahaliangchen). All rights reserved.**

本项目采用 **Apache License 2.0** 开源协议，详见 [LICENSE](LICENSE) 与 [NOTICE](NOTICE)。个人、学术及商业使用均免费开放；二次分发或衍生作品请保留原始版权与 `NOTICE` 署名声明。
