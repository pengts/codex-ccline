# codex-ccline

基于 [CCometixLine 2.0.1](https://github.com/Haleclipse/CCometixLine/tree/v2.0.1) 的轻量 Codex CLI 原生状态栏，用 Rust 实现。

在终端底部显示模型与 effort、Fast 后缀、目录、会话名称、时长、上下文用量和账户 weekly 剩余额度。Git 状态、累计缓存命中率和独立 Fast 字段可按需添加，默认不显示。面向标准 OpenAI Codex CLI，通过实验性 MCP 状态栏接口接入，支持主状态行、下方子代理行、多行布局和左右分组。

[快速开始](#快速开始) · [配置](#配置) · [指标口径](#指标口径) · [常见问题](#常见问题) · [参与开发](CONTRIBUTING.md)

## 展示效果

以下是默认配置的内置样例，不是真实会话数据；实际终端中各字段带有颜色：

```text
◆ gpt-5.3-codex high fast | ▣ projects/codex-ccline | # 状态栏移植 | ◷ 15m | ◑ 42% · 84.0k tokens | ◷ Weekly 剩余 62%
```

- 使用 ccline 的文本模板、Unicode 仪表和颜色组件。
- 字段可增删、排序，可调整图标、颜色、分隔符和上下文仪表样式。
- 一个常驻 Rust 进程处理状态栏请求，刷新时不重新启动渲染程序。
- Fast 状态直接读取当前会话快照；切换模式或会话时自动更新，不按模型名称或速度猜测。
- 启用 Git 字段后，查询在后台执行，默认缓存 2 秒；已读取的会话起始时间缓存在内存中。
- 默认不发起网络请求；启用更新检查后仅访问本项目 GitHub Releases，不依赖 Node.js、tmux 或修改版 Codex。
- 子代理按父会话精确绑定，根据回合记录区分运行、完成、失败和中断。
- `watch` 在独立终端窗格中显示全部直属子代理，支持任务详情、最近活动、模型、上下文及回合耗时；底栏可切换为数量总览。
- `compact` 将子代理横向排列在原生底栏，每个上下两行，固定显示前 1–3 个并明确提示剩余数量，无需另开终端。
- `edit` 提供终端交互配置和样例预览；支持 13 套配色与四种皮肤。
- 缺失数据和读取错误会明确显示，不用虚假的零值代替。

## 当前状态与兼容性

当前版本为 **0.4.2**，目前通过源码构建安装，尚未发布 GitHub Release、crates.io 或 npm 包。

| 项目 | 要求或验证情况 |
| --- | --- |
| Codex CLI | 要求 0.171.0 或更高，需支持实验性 **Custom status line**；实际终端接入已验证 0.172.0 和 0.174.0；左右对齐及填充皮肤需要 0.174.0+ |
| 操作系统 | 已在 macOS Apple Silicon 上构建和测试；其他系统尚未验证 |
| Rust | 仅源码构建需要；`Cargo.toml` 声明最低 1.88，实际构建使用 1.100.1，建议使用当前 stable |
| 系统编译工具 | 源码构建需要可用的本机链接器；macOS 通常使用 Xcode Command Line Tools |
| Git | 启用 `git` 字段时，`git` 必须在 Codex 服务进程的 `PATH` 中 |
| SQLite CLI | 显示子代理，或 `duration` 读取 `state_5.sqlite` 时，需要支持 `-json` 的 `sqlite3` |
| curl | 启用更新检查或执行 `update` 时需要 |
| 字体 | 默认 `unicode` 无需 Nerd Font；选择 `nerd` 时需要相应字体 |
| Python | 仅集成测试需要 Python 3.11+；运行状态栏不需要 |

状态栏接口仍是 Codex 的实验性功能。本项目没有修改 Codex 二进制，但接口和本地会话存储格式的变化可能需要适配。接口来源见 [Codex 0.172.0 官方示例](https://github.com/openai/codex/blob/rust-v0.172.0/codex-rs/skills/src/assets/samples/create-statusline/SKILL.md)。

### 第二版与宿主限制

- **0.171–0.173**：支持 `plain` / `bracket`、主行和子代理多行，`right` 必须为空。
- **0.174.0+**：增加自动左右对齐、`pill` / `powerline` 背景绘制。填充皮肤需要 `glyphs = "nerd"` 和 Nerd Font，不会静默替换成别的皮肤。
- **`compact` 需要 0.174.0+**：依赖原生列布局和单行截断。旧宿主会明确报错，不会自动替换为其他布局。
- **多行需要 Codex 全屏模式。** 非全屏/终端滚动模式通常只为状态栏保留一行；插件无法增加宿主分配的高度。
- 全屏底部通常最多容纳 3–4 行，提示栏、窄窗口和换行还会占用空间。`layout.max_rows` 是插件输出上限，不是扩展 Codex 高度的开关。
- 仍不提供缓存到期倒计时、无来源的性能估算、Claude 专属指标、自定义主题文件或全部 ccline 预设。

## 快速开始

### 1. 构建并预览

```sh
git clone https://github.com/pengts/codex-ccline.git
cd codex-ccline
cargo build --release --locked

./target/release/codex-ccline check --config ./config.toml
./target/release/codex-ccline preview --config ./config.toml
```

`preview` 使用固定的演示数据，不读取真实会话。可以先编辑仓库中的 [config.toml](config.toml)，再预览布局。

### 2. 安装并启用

```sh
./target/release/codex-ccline install --config ./config.toml --activate
```

这条命令会：

1. 将程序和显示配置放入 `<Codex home>/codex-ccline/`。
2. 在 `<Codex home>/config.toml` 注册 `mcp_servers.codex-ccline`。
3. 启用 `features.tui_extensions_statusline`，并将当前状态栏切换为本项目。

`--activate` 会改变已有的状态栏选择。若只想安装和注册、稍后手动切换，省略它即可。

如果配置已显式设置 `tui_extensions_statusline = false`，安装器会报错停止。请先在 Codex 的 `/experimental` 中启用 **Custom status line**，然后重新安装。

### 3. 重启 Codex CLI

在 `/statusline` 中打开 **Choose a status line provider**，确认选中 **Codex CCometixLine**。新会话尚未产生统计数据时，部分字段显示“未提供”是正常状态。

### 4. 让子代理显示在下方

在 Codex 中用 `/tui` 选择全屏模式，重启后生效。也可以在 **Codex 全局配置**的已有 `[tui]` 表中设置：

```toml
[tui]
fullscreen_transcript = true
```

不要重复创建已有的 `[tui]` 表，也不要把此项写进本插件的显示配置。使用 `--no-alt-screen` 会限制全屏模式；请从正常终端启动 Codex。

默认配置启用子代理，保留最多 3 行：主状态行、子代理行以及必要的剩余任务提示。要完整显示三个子代理，通常需要 4 行空间；即使设 `max_rows = 4`，宿主仍可能因提示栏而裁剪。

```sh
./target/release/codex-ccline preview --config ./config.toml --subagents
```

这个命令的三个子代理是固定样例。实际接入已使用隔离的 Codex 0.172.0 全屏终端与模拟任务记录验证，不会为了验证而启动模型任务。

### Codex 数据目录

目录选择优先级为：`--codex-home` → `CODEX_HOME` 环境变量 → `~/.codex`。

标准 Codex 默认使用 `~/.codex`，无需额外指定。也可以显式传入该目录：

```sh
./target/release/codex-ccline install \
  --codex-home "$HOME/.codex" \
  --config ./config.toml \
  --activate
```

如果通过 `CODEX_HOME` 使用自定义目录，请在安装、编辑和卸载时保持一致。连接远程 app-server 时，应在 **app-server 所在机器**上安装；程序路径、Git 和会话记录都需要在该机器上可访问。

## 配置

安装后的显示配置默认位于：

```text
~/.codex/codex-ccline/config.toml
```

使用自定义 Codex home 时，对应文件为 `<Codex home>/codex-ccline/config.toml`。这是本项目的显示配置，与上一级 Codex 全局 `config.toml` 分开。

从仓库中的[完整配置](config.toml)开始修改。顶层字段和配置表是必需的，下面只展示可替换的布局部分：

```toml
[[line]]
left = [
    "model",
    { metric = "dir", icon_color = "bright_yellow", options = { style = "parent" } },
    "session_name",
    "duration",
    { metric = "context", widget = "gauge", bar = "eighths", format = "{pct}%[ · {tokens} tokens]" },
    "weekly",
]
right = []
```

删除某个条目即可停用该字段，移动条目即可调整顺序。每行左右两侧合计最多 12 个条目，至少一侧非空。增加 `[[line]]` 可以增加主状态行。

0.4.1 的 `model` 默认在同一个 block 中用单空格连接名称、effort 和 Fast 后缀。默认配置与紧凑示例已移除独立 `fast`、`git`、`cache` 条目。已有个人配置不会在升级时被覆盖：请从实际使用的 `[[line]].left/right` 删除这三个条目；子代理 rows 中如有 `git` / `cache` 也可删除。不要删除必需的 `[git]` 配置表，没有启用 Git 字段就不会启动 Git 查询。

如果以前给 `model` 指定了自定义 `format`，改为以下条目即可应用合并样式：

```toml
{ metric = "model", format = "{name}[ {effort}][ {fast}]" }
```

没有自定义格式时只写 `"model"` 即可。块内部使用单空格，不再输出 `·` 或独立的 Fast 图标；块之间仍使用 `separator`。目录、会话名称、时长、上下文和 Weekly 可以按原顺序保留。

修改后检查并预览：

```sh
"$HOME/.codex/codex-ccline/codex-ccline" check
"$HOME/.codex/codex-ccline/codex-ccline" preview
```

自定义目录请为命令添加 `--codex-home`，或直接用 `--config` 指向显示配置。**修改配置后需要重启 Codex**，服务启动时才会重新加载配置。

### 子代理配置

```toml
[subagent]
enabled = true
display = "rows"
refresh_ms = 2000
show_completed = false
left = [
    { metric = "task.label", icon = "" },
    "task.status",
    "model",
    "task.elapsed",
    { metric = "context", widget = "gauge", format = "{pct}%[ · {tokens} tokens]" },
]
right = []
```

`show_completed = false` 隐藏完成、中断和关闭的任务，失败及数据读取错误仍显示。失败任务即使随后关闭，仍保留失败状态。`refresh_ms` 允许 500–60000。当前显示直属子代理，不把无关会话或孙级任务混入列表；切换到某个子代理后可以查看它自己的直属任务。

从 0.4.2 起，`rows`、`summary`、`compact` 都在**成功确认没有可展示子代理**时隐藏整个子代理区域，不留空行、分隔符或“子代理 0”。默认配置下，未派任务、所有任务正常完成/中断/关闭后只保留主状态行；出现新任务或新回合后按刷新间隔恢复。若显式设置 `show_completed = true`，历史完成任务仍可展示，不会因为没有运行中的任务而隐藏。初次尚未完成查询仍显示“读取中”，读取失败不会被当作空任务列表。

空间不足时最后一行显示“另 N 个子代理”及名称；完整列表可在 Codex `/subagents` 中查看。尚未开始的任务显示“启动中”；`open` 父子关系本身不表示任务仍在运行。

`display = "rows"` 保持每个子代理一行；旧配置未写 `display` 时也是此模式。`display = "summary"` 改为一行数量总览：存在可展示任务时，数量仍统计全部直属子代理，包括已完成任务；没有可展示任务时整行隐藏。总览同时区分启动、运行、完成、失败、中断、关闭及读取错误。总览模式不查询子代理 Git，也不为分页会话读取上下文日志；legacy 仍需日志确定状态。保留的 `left` / `right` 配置仅用于 `rows` 模式。

任务来源是 `state_5.sqlite.thread_spawn_edges` 的精确父子关系。分页会话从 `thread_history_1.sqlite.thread_turns` 读取最新回合；legacy 会话按元数据中的精确路径增量读取 rollout。只在配置 `context` / `cache` 时为分页子代理读取其 rollout，缺少相应记录则明确显示“未提供”。

**子代理读取失败后的恢复规则**：底栏立即显示错误及“定期重读”，详细原因写入 MCP stderr；随后按 `subagent.refresh_ms` 继续读取，重读期间保留错误，不用旧数据冒充正常结果。日志只提交成功读取的偏移，未完整写入的记录不会被跳过。只有新的完整读取成功后才清除错误，并在 stderr 记录“subagent: 读取已恢复”。此后若确实没有可展示任务，再隐藏区域。持续损坏的数据会持续报错；Git、会话时长及更新检查的错误处理不受此规则影响。

子代理上下文百分比遵循已核对的 Codex 0.172 口径：最后一条 `token_count` 的当前 token 数与窗口大小，扣除该版本规定的 12000-token 固定基线计算百分比。主会话仍直接使用官方快照中的百分比。压缩后没有新用量时显示未提供，不将累计 token 当作当前上下文。

### 同一终端内的紧凑子代理布局

`compact` 在底栏保留一条主状态行，将前三个可见子代理横向排列在下面两行。每个子代理作为一个完整列：上行是名称、状态和最近活动摘录，下行是模型、推理等级、上下文占用与当前回合耗时。无需运行 `watch`。

在实际使用的个人配置（默认 `~/.codex/codex-ccline/config.toml`）**已有 `[subagent]` 中**设置，不要重复创建表：

```toml
display = "compact"
compact_columns = 3
```

保持 `enabled = true`、恰好一个 `[[line]]`、`layout.max_rows >= 3`，然后重启 Codex。`max_rows = 6` 可以保留，但 compact 最多输出三行，不会扩展宿主高度。也可以运行 `edit`：按 `m` 切换到 compact，按 `c` 在 1、2、3 列间切换，`Ctrl+S` 保存。升级安装会保留已有个人配置，拉取或构建源码本身不会切换显示模式。

以下为简化的示意，数值不是实时数据：

```text
子代理 4 · 运行 4 · 另 1 个未展开 | 主会话模型 xhigh fast | 目录 | 会话名 | 时长 | Weekly 93%
/root/layout 运行中 · 最近(5s前): 修改布局 │ /root/git_field 运行中 · 最近(3s前): 执行测试 │ /root/duration 运行中 · 最近(4s前): 检查计时
gpt-5.3-codex high fast? | 7% · 67.3k | 32s │ gpt-5.3-codex high fast? | 8% · 76.0k | 28s │ gpt-5.3-codex high fast? | 5% · 48.7k | 21s
```

- **固定展示**：沿用明确父子关系，按创建时间、ID 的稳定顺序选择前几个，不按时间自动轮换。总数涵盖全部直属子代理；`show_completed` 控制哪些任务可展开，剩余可见任务明确显示“另 N 个未展开”。例如完成的任务在默认设置下会退出展开列表，后面的任务补上；全部退出后，主行的子代理统计和下面两行一起消失。
- **保护主行**：数量和剩余提示放在主行开头。保留已有 `[[line]]` 字段与顺序，`right` 接在 `left` 后；整条主行限制为一行，过长会标记省略号。可参考 [紧凑示例配置](examples/compact.toml) 精简字段，而不必覆盖整份个人配置。
- **防止串行**：每个子代理的上下两行属于同一个原生 `col`；每条文本设置 `maxLines = 1`，不允许长描述把模型信息挤到第四行。长名称、模型和活动先按终端字符宽度生成有省略号的摘录，宿主再按实际可用宽度截断；完整内容可用 `/subagents` 或 `watch` 查看。
- **窄窗口**：Codex 快照不提供终端列数，插件不会猜测或自动减少列数。180 列可容纳此示例的三列；约 120 列建议设置 `compact_columns = 2`，80 列建议设为 `1`。这些是示例参考宽度，实际取决于文字长度。保持三列并继续缩窄时，右侧列可能只剩省略号；宿主不保证平均分配列宽。
- **高度仍由宿主决定**：需要 Codex 全屏模式。正常预算下为主行加两行子代理；极小窗口或其他提示占用高度时，宿主仍可能裁剪。`compact_columns` 只控制列数，不改变高度上限。
- **数据来源**：复用 `watch` 的本地活动与用量读取，不启动额外服务。最近活动是记录摘录，并显示记录距今时间；不是模型推测的实时工作内容。模型、上下文、耗时缺失时明确显示未提供，读取错误会在数量总览和相应任务列中显示，详细原因写入 MCP stderr。
- **外观**：主行继续使用已有字段和皮肤；任务列使用当前 palette/color_depth 的语义颜色及固定两行布局。`[subagent].left/right` 保留用于 rows 模式，不用于 compact。

在仓库中检查和预览：

```sh
./target/release/codex-ccline check --config examples/compact.toml
./target/release/codex-ccline preview --config examples/compact.toml --subagents --width 180
```

文本预览按显式宽度等分列，用于检查字段；原生 Codex 按内容分配列宽，两者不是像素相同的截图。已在官方 Codex 0.174.0 的隔离 PTY 中检查三列布局从 180 缩到 120、80、45 再恢复 180 列：每列仍为两行，分隔线对齐，窄处标记截断。测试使用内置样例，不启动模型任务。

### 底栏总览与独立监控面板

适合三个及更多子代理：底栏保留主状态行和一行数量总览，完整列表放在终端自带分屏、另一个终端窗口或已有的 tmux 窗格中。程序不会自动创建分屏，也不需要 tmux。

1. 升级程序后，在实际安装目录的显示配置中，将已有 `[subagent]` 下的 `display` 设为 `"summary"`，保持 `enabled = true`。也可运行 `edit`，按 `m` 切换布局，再按 `Ctrl+S` 保存。
2. 保持 `layout.max_rows` 大于主状态行数量；只有一个 `[[line]]` 时设为 `2` 即可。保留 `6` 也可，但不会扩展 Codex 底部高度。重启 Codex。
3. 在主会话中用 `/status` 查看会话 ID，在同一台机器的另一个终端窗格运行：

```sh
"$HOME/.codex/codex-ccline/codex-ccline" watch --thread '<主会话ID>'
```

请替换占位符。自定义数据目录时追加 `--codex-home /absolute/path/to/codex-home`，或设置 `CODEX_HOME`。SSH 场景应在运行 Codex 的远端主机执行面板；它不会从本机猜测远端会话。找不到指定 ID、数据库缺失或格式不兼容时明确退出。

下面是示意数据：

```text
子代理 3 · 运行 2 · 完成 1
子代理           状态      模型                    上下文占用           回合耗时
/root/layout     运行中    gpt-5.3-codex · high    50% · 56000 tokens   2m15s
/root/git_field  运行中    gpt-5.3-codex · medium  25% · 34000 tokens   1m48s
/root/duration   已完成    gpt-5.3-codex · high    10% · 20800 tokens   1m32s
```

- `↑` / `↓` 或 `j` / `k` 选择任务，任务超出窗口时翻页；`Home` / `End` 跳到首尾。
- 下方显示选中任务的完整模型、上下文、当前回合任务和最近活动；`PgUp` / `PgDn` 滚动详情，`q` / `Esc` / `Ctrl+C` 退出。
- 窗口至少 71 列、12 行。较窄时压缩列宽并将活动放入详情区；所有省略均标记 `…`，完整内容可在详情区滚动查看。
- 默认每 2000 毫秒读取一次，`--refresh-ms 1000` 可改为每秒。面板按秒刷新耗时，并显示最近一次成功读取时间；时间戳以 UTC 标注。
- 面板始终列出全部直属子代理，包括完成、中断和关闭任务；不自动混入孙级任务，也不跟随其他终端切换主会话。查看另一个主会话需重新指定 ID。

一次性打印全部详情（无需交互终端）：

```sh
"$HOME/.codex/codex-ccline/codex-ccline" watch --thread '<主会话ID>' --once
```

数据口径：

- **任务内容**：当前回合最近一条实际用户消息，保持原文，不根据名称生成摘要；因此可能是最近一次补充指令。未记录时显示“未提供”。
- **最近活动**：分页历史中当前回合最后一项记录，支持进度消息、命令、工具调用及文件修改等；legacy 从 rollout 新增消息/工具记录读取。标注记录时间，不把最近活动声称为实时正在执行的操作；未知类型保留类型名并注明尚未支持详情。
- **模型与上下文**：复用已有会话元数据及 token 记录；缺少 rollout 或 token 记录时上下文显示“未提供”，不拿主会话数据代替。上下文占用沿用底栏口径，不是累计 token 消耗。
- **耗时**：当前或最近回合的开始到结束时间；运行中按当前时间计算，已完成后停止增长。不是跨所有回合的累计工作时间。
- **读取与错误**：数据库只读；每个分页子代理只查询当前回合最新任务和活动，日志按偏移增量读取。新增面板独立于底栏进程读取数据，不启动 Codex/app-server、不调用模型、不抓取 `/subagents` 界面。两者共享解析规则，落盘时间可能晚于 Codex 实时事件。
- 数据库/JSON 损坏、必需字段错误或未完整写入的日志会让面板退出并打印具体原因，恢复终端；不会保持旧表格假装刷新成功。修复或写入完成后手动重新启动。沿用现有读取限制：最多 128 个直属子代理，单次待读取 rollout 超过 8 MiB 显式报错。

`watch` 不读取底栏显示配置；`--config` 不适用于该命令。此版本不修改已有个人配置，升级后需要按上述步骤启用总览。

### 交互式编辑

已安装到标准 Codex 默认目录时，编辑实际使用的个人配置：

```sh
"$HOME/.codex/codex-ccline/codex-ccline" edit
```

在源码目录中修改仓库配置并预览：

```sh
./target/release/codex-ccline edit --config ./config.toml
```

这两个命令编辑的是不同文件。自定义 Codex home 请使用对应目录中的程序，并添加 `--codex-home /absolute/path/to/codex-home`。保存显示配置后重启 Codex CLI 生效。

- `↑` / `↓` 选择，`Enter` 切换设置或编辑字段；字段可输入名称或 TOML 内联表。
- `Tab` 在各主行的 left/right 与子代理 left/right 之间切换。
- `m` 在子代理逐行显示 `rows`、数量总览 `summary`、两行多列 `compact` 之间切换；`c` 切换 compact 的 1–3 列。
- `J` / `K` 排序，`Delete` 删除字段，`n` 新增主行，`D` 删除当前主行。
- `Ctrl+S` 校验并保存，`q` / `Esc` 放弃。非法配置不会保存。
- 下方预览是样例，不是实时统计；终端过小时可能需要扩大窗口查看。

已有 0.1 配置可以继续使用。编辑器只在保存时把新增选项写入文件；没有 `[subagent]` 的旧配置会保持关闭，用户可在编辑器中开启。

### 外观与缓存选项

| 配置 | 支持的值或含义 |
| --- | --- |
| `glyphs` | `unicode`、`ascii`、`nerd` |
| `color_depth` | `auto`、`16`、`256`、`truecolor`、`none`；`auto` 在存在 `NO_COLOR` 时关闭颜色，否则保留配置色彩，由宿主绘制 |
| `separator` | 非空分隔符，两侧空格数需相同且为 0–8；例如 `" \| "` |
| `git.cache_ms` | 250–60000 毫秒，默认 2000 |
| `git.timeout_ms` | 250–30000 毫秒，默认 2000；共享盘可按实测适当调高 |
| `layout.max_rows` | 1–8，默认 3；启用子代理需至少留一行，实际可见高度仍由 Codex 决定 |
| `update.check` | 默认 `false`；开启后按需检查本仓库正式 Releases，并要求主行含 `update` 字段以显示结果或错误 |
| `update.interval_hours` | 成功检查结果的缓存时长，必须大于 0，默认 24 小时 |

Git 缓存到期后，后台查询期间继续显示上次成功的分支和状态，不再显示“刷新中”，避免文字宽度反复变化。查询成功后更新实际状态；查询失败或超时时显示“错误”，不会继续用旧结果掩盖失败。首次还没有任何结果时仍显示“读取中”。主状态行与子代理行采用相同规则。

固定兼容选项为：`version = 2`、`preset = "cometix"`、`layout.width/padding = "auto"`、`layout.reserve = 0`。

`skin` 支持 `plain`、`bracket`、`pill`、`powerline`；`fill` 支持 `solid`、`tinted`。`palette` 支持 `terminal`、`catppuccin-mocha`、`catppuccin-latte`、`dracula`、`nord`、`tokyo-night`、`rose-pine`、`gruvbox`、`anthropic-clay`、`powerline-dark`、`powerline-light`、`powerline-rose-pine`、`powerline-tokyo-night`。

Powerline 的 `join` / `end` 支持 `flat`、`arrow`、`round`、`slant`、`backslant`、`flame`、`pixel`。窗口空间不足时宿主可能显示省略号，当前不实现 ccline 全部字段优先级压缩策略。

### 单个字段选项

| 选项 | 说明 |
| --- | --- |
| `metric` | 下方指标表中的名称 |
| `icon` | 自定义图标；空字符串隐藏图标 |
| `icon_color` | 仅图标颜色 |
| `color`、`fg` | 文本基础颜色，`fg` 优先；次要文本和告警仍可能使用各自颜色 |
| `widget` | `text`；`context` 和 `cache` 还支持 `bar`、`gauge` |
| `bar` | 条形图使用的字形：`blocks`、`eighths`、`shapes`、`dots`、`braille`、`ascii` |
| `cells` | 条形图长度，1–40，默认 10 |
| `format` | 文本模板；`{field}` 插值，`[ ... ]` 表示可选内容 |
| `levels` | 递增的 0–100 阈值和 `good`、`warn`、`crit`，例如 `[[50, "warn"], [80, "crit"]]` |
| `coloring` | `steps` 或 `gradient`，用于仪表组件 |
| `options.style` | 仅 `dir` 支持：`name`、`parent`、`full`、`tilde`、`short` |

颜色接受 ANSI 名称，如 `bright_yellow`，以及 `#rrggbb`、`#rgb`、`256:n`、`16:n`。Codex 原生接口的颜色表达与终端 ANSI 不完全相同：亮色采用基础色加粗，部分颜色转换为 RGB，因此预览与不同终端主题下的最终颜色可能略有差异。

`gauge` 是一个随比例变化的字符，字形由 `glyphs` 决定；`bar = "eighths"` 控制的是 `widget = "bar"` 的八分之一格精度，不会把 `gauge` 扩展成多格进度条。

## 指标口径

| 指标 | 显示内容 | 模板字段 |
| --- | --- | --- |
| `model` | 模型名称、推理等级与 Fast 后缀，合为一个 block | `name`、`effort`、`fast` |
| `fast` | 当前会话 Fast 开关；由 service tier 自动识别 | `status`、`tier`、`label` |
| `dir` | 工作目录；`parent` 显示最后两级目录 | `path`、`name` |
| `session_name` | 当前会话名称；没有名称时显示“未命名” | `name` |
| `duration` | 当前时间减去会话创建时间，包含空闲和恢复会话之前的时间 | `elapsed` |
| `git` | 分支、工作区状态、ahead/behind；`*` 表示有改动 | `branch`、`status`、`ahead`、`behind` |
| `context` | Codex 报告的当前上下文占用百分比与 token 数 | `pct`、`tokens`、`window` |
| `cache` | 当前会话累计输入 token 的缓存命中率 | `hit`、`read`、`input` |
| `weekly` | Codex 当前账户的七天额度剩余百分比，仅用于主状态行 | `remaining`、`used`、`status` |
| `update` | 新正式版本提示；已是最新或尚无 Release 时不显示 | `version` |
| `task.label`、`task.name` | 子代理规范路径/名称，缺失时显示其 ID | `name` |
| `task.status` | 子代理回合状态 | `status` |
| `task.elapsed` | 当前或最近回合耗时；已结束时停止增长 | `elapsed` |

缓存命中率计算方式为：

```text
累计缓存命中率 = cache_read_input_tokens / total_input_tokens × 100%
```

它不是缓存剩余有效时间，也不是仅最近一次请求的命中率。`context.tokens` 使用 Codex 的当前上下文 `used_tokens`，不以累计输入/输出 token 替代。

### Fast 模式

从 0.4.1 起，`model` 的默认模板为 `{name}[ {effort}][ {fast}]`。模型、effort 和 Fast 后缀属于同一个 block，例如 `GPT-6.2-Astra xhigh fast`；确认未开启 Fast 时只显示 `GPT-6.2-Astra xhigh`。这是显示选项，不会改变 Codex 的服务等级。数据来自当前快照的 `thread.model.service_tier`，每次刷新重新读取，无需额外网络请求、日志扫描或配置文件推断。

| Codex 报告的值 | `model` 后缀 | 可选独立 `fast` 字段 |
| --- | --- | --- |
| `fast` / `priority` | `fast` | `Fast 开` |
| `normal` / `default` | 不加后缀 | `Fast 关` |
| 字段缺失或 `null` | `fast?` | `Fast 未提供` |
| 其他服务等级 | `fast?` | `Fast 未知（等级名称 / 原值）`，没有名称时仅显示原值 |

官方 Codex 0.172/0.174 在会话设置确认后将 `priority` 映射为 `fast`、默认模式映射为 `normal`；初始化期间可能尚未提供该字段。其他自定义等级不会按名称模糊匹配为 Fast。非字符串、空字符串或控制字符会被明确报告为无效快照。

若模型支持，可在 Codex 中用 `/fast` 切换；插件在收到新快照后更新显示。`tier` 是原始服务等级，`label` 是 Codex 提供的展示名称。只有展示名称而没有 `service_tier` 时仍显示未提供。

`fast?` 表示无法确认，不能当作关闭。只有展示名称 `Fast` 而没有有效的 `service_tier` 时也显示 `fast?`。如果需要单独查看原始状态，旧的 `fast` 指标仍然支持，例如：

```toml
{ metric = "fast", icon = "", format = "Fast {status}" }
```

目前本地子代理记录没有提供服务等级，因此默认模型块和 compact 模型行会显示 `fast?`，不继承主会话的 Fast 状态。旧的自定义模板 `{name}[ · {effort}]` 仍有效，但不包含 Fast 后缀。修改实际使用的配置后，检查并重启 Codex。

### Weekly 剩余额度

0.2.2 默认在主状态行末尾添加 `"weekly"`。已有安装升级时会保留个人配置，需要自己在已有 `[[line]].left` 中加入该条目，再重启 Codex。

例如，可使用以下字段配置来自定义文字（放入已有的 `left` 数组，不要单独替换整个配置）：

```toml
{ metric = "weekly", icon = "", format = "Weekly [剩余 {remaining}%][{status}]" }
```

- 直接使用当前 Codex 状态栏快照的 `account.rate_limits`，匹配 `limit_id = "codex"` 和 `window_minutes = 10080`，计算 `100 - used_percent`。七天窗口可以出现在 primary 或 secondary，不能把 secondary 固定当作周额度。
- 这是账户在当前七天额度窗口内的共享余量，不是本会话剩余 token，也不是按本地自然周推算。插件不额外调用额度接口、不扫描其他会话、不从使用量猜套餐。
- `remaining` 表示剩余百分比，`used` 表示已用百分比。保留最多一位小数；不足 0.1% 时显示 `<0.1%`。Codex 允许已用量超过 100%，此时保留负的剩余百分比，明确反映超额，不裁成正常的零。
- 没有账户数据、没有明确七天窗口或 Codex 未提供套餐额度时显示 `weekly: 未提供`。插件只显示 Codex 快照实际提供的数据。
- 重置时间已过而新快照未到时显示 `Weekly 待更新`，不会自行补满 100%。重复窗口、负的已用比例或无效时间显示错误；类型错误由快照解析明确报告。
- 当前只支持文本展示；将来若宿主提供其他套餐额度字段，需要明确其口径后再适配。

### 会话时长的数据来源

- Codex home 中存在 `state_5.sqlite`：通过 `sqlite3 -readonly` 按精确会话 ID 读取 `threads.created_at`。
- 不存在该数据库：在 `sessions` 和 `archived_sessions` 中按精确 ID 寻找 rollout，只读取首条 `session_meta`。
- 成功读取后按会话缓存。初次查找尚无记录时显示“未记录”，观察到会话状态变化后再次查询。
- 数据库或记录损坏、重复记录、格式错误会显示错误，不会改用另一来源掩盖失败，也不会从会话 ID 猜测时间。

该读取方式依赖 Codex 的本地存储结构。只需要模型、Git、上下文等信息时，可以从布局中移除 `duration`，避免读取本地会话记录。

## 运行开销

2026-12-10 在 macOS Apple Silicon 上对 **0.2.0** release 构建做短时测试：

| 测量项 | 结果 |
| --- | --- |
| 可执行文件大小 | 约 1.4 MB |
| 关闭子代理时服务 RSS | 约 3.3 MiB |
| 500 次主行缓存刷新中位数 / P95 | 约 0.09 ms / 0.14 ms |
| 三个活动子代理时服务 RSS | 约 3.4 MiB |
| 三个子代理的 500 次刷新中位数 / P95 | 约 0.14 ms / 0.16 ms |

测试使用样例快照、临时 Git 仓库及模拟父子关系/回合记录；子代理场景继续以每秒一次读取 5 秒，后台查询按默认 2 秒周期进行。子代理日志未提供上下文时显示未提供；上述数字不衡量大型 rollout 首次扫描。

数据不包含 Codex 绘制开销，RSS 不包含临时 `git` / `sqlite3` / `curl` 子进程，也不代表大型仓库或长期运行。交互式配置界面只在运行 `edit` 时启用。默认关闭更新检查；打开后的网络行为见下方说明。

可以运行 `tests/integration.py --benchmark` 重测主状态行的延迟、内存和短时空闲 CPU 时间。

0.3.0 独立面板的补充短测：同一台 macOS Apple Silicon 机器上，三个模拟 legacy 子代理、500 毫秒读取间隔（比默认更频繁），约 5.1 秒内面板 RSS 从 2.2 MiB 到 2.6 MiB，进程 CPU 时间增加约 0.02 秒。该数字不含临时 SQLite 子进程，不代表长日志首次读取、分页历史或长期运行的开销；面板只在执行 `watch` 时运行。

## 命令

以下以 `codex-ccline` 代表构建出的 `./target/release/codex-ccline`，或安装目录中的完整程序路径。安装器不会把该目录自动加入 `PATH`。

| 命令 | 用途 |
| --- | --- |
| `preview` | 用内置样例预览；支持 `--plain`、`--json`、`--subagents`、`--width N` |
| `edit` | 交互配置、排序、左右分组、多行和皮肤预览 |
| `watch --thread ID` | 独立终端监控全部直属子代理；`--refresh-ms N` 设置间隔，`--once` 打印一次 |
| `update` | 手动检查本项目 GitHub 正式 Releases，不安装更新 |
| `check` | 检查显示配置；错误时退出码非零 |
| `render --snapshot FILE` | 读取一个 Codex `StatuslineState` JSON，结合本地数据渲染一次 |
| `serve` | 通过标准输入/输出运行 MCP 服务，由 Codex 调用 |
| `install` | 复制程序、写入显示配置并注册 MCP 服务 |
| `install --activate` | 安装并启用、选择本状态栏 |
| `uninstall` | 移除 MCP 注册；当前选中本项目时切回默认状态栏 |
| `--help`、`--version` | 查看帮助或版本 |

`--config FILE` 指定本项目的显示配置，`--codex-home DIR` 指定 Codex 数据目录，两者含义不同。缺失的显式配置路径会报错。`serve` 没有请求时会等待，这是正常行为。

## 更新与卸载

### 更新提示

0.174.0+ 可以把 `"update"` 放在主行 `right`；旧版放在 `left`。同时设 `[update] check = true`。通过 `curl` 查询 `pengts/codex-ccline` 的正式 Releases，不读认证文件，不自动下载或执行更新。

成功结果缓存到 `<Codex home>/codex-ccline/update-cache.json`，默认 24 小时后再次检查。没有正式发布版本是有效的空结果；网络失败、限流、格式错误会显示错误并停止该进程内自动重试，重启或手动运行 `update` 再检查。当前环境真实网络检查遇到 GitHub HTTP 403，已确认明确报错；空列表、新版本和错误响应通过离线测试覆盖。

### 更新程序

在源码目录更新并重新安装：

```sh
git pull --ff-only
cargo build --release --locked
./target/release/codex-ccline install
```

不传 `--config` 时会保留已安装的显示配置；不传 `--activate` 时会保留当前状态栏选择。自定义 Codex home 仍需传入同一个 `--codex-home`。重启 Codex 后使用新版本。

卸载默认目录中的注册：

```sh
"$HOME/.codex/codex-ccline/codex-ccline" uninstall
```

卸载会保留程序和显示配置，方便重新启用；不会恢复之前的第三方 provider，也不会关闭共享的实验性功能开关。重启 Codex 后，如不再需要，可以手动删除 `<Codex home>/codex-ccline/` 目录。

## 常见问题

| 现象 | 处理方式 |
| --- | --- |
| `/statusline` 找不到本项目 | 确认 Codex 版本、安装使用的 Codex home 和服务所在机器一致；启用 **Custom status line** 并重启 |
| `Fast 未提供` / `Fast 未知（…）` | 前者表示 Codex 没有报告 service tier；后者保留了其他等级的原值。不根据模型名称、推理等级或生成速度判断 Fast |
| `duration: 未记录` | 当前会话尚无可读取的起始记录；不推测时长，会话状态变化后再查询 |
| `context: 未提供` / `cache: 未提供` | Codex 尚未提供相应统计；输入 token 为零时缓存比例也未定义 |
| `weekly: 未提供` / `Weekly 待更新` | 前者表示宿主没有提供明确的 Codex 七天额度；后者表示旧窗口已到重置时间，等待新快照，不会本地推算余额 |
| 字段显示“错误” | 查看 MCP stderr 中的具体原因，或使用实际快照运行 `render`；子代理按下述规则定期重读，其他本地数据错误修复后重启服务 |
| `git: 错误` | 确认 Git 和仓库有效；按 `git.timeout_ms` 超时。共享盘可设为 3000–5000 后检查并重启 |
| `duration: 错误` | 检查 `sqlite3` 和会话数据库/记录格式；数据库错误不会转而使用 rollout 时间 |
| 配置修改后没有变化 | 先执行 `check`，然后重启 Codex；配置不热加载 |
| 状态栏没有颜色 | 检查 `color_depth` 和 `NO_COLOR`；默认尊重 `NO_COLOR`，宿主主题也影响最终颜色 |
| 子代理只在正文出现，底部不显示 | 确认启用 `[subagent]`，并启用 Codex 全屏模式；不要使用 `--no-alt-screen` |
| 右侧或填充皮肤报版本错误 | 需要 Codex 0.174.0+；旧版使用 plain/bracket 和空 right |
| 子代理显示“错误（定期重读）” | 检查 MCP stderr 的原因；按 refresh_ms 重读，成功后恢复。错误不等于没有任务，不会直接隐藏 |
| 子代理结束后整块消失 | 默认行为；无可展示任务时隐藏，新任务出现后恢复。要保留历史任务，设置 show_completed = true |

## 开发与测试

在仓库根目录执行：

```sh
cargo fmt --all -- --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked --all-targets
cargo build --release --locked
python3 tests/integration.py
python3 tests/subagents.py
python3 tests/editor.py
python3 tests/watch.py
```

集成测试需要 Python 3.11+、Git 和 `sqlite3`，使用临时 Codex home 和临时 Git 仓库，覆盖安装/卸载、MCP 发现与读取、会话隔离、缓存、数据缺失和错误展示。当前集成测试及其进程管理方式已在 macOS 验证。

测量缓存刷新延迟、RSS 和短时空闲 CPU 时间：

```sh
python3 tests/integration.py --benchmark
```

基准测量使用 POSIX `ps`，不是 Windows 测试。指定另一份已构建二进制时可添加 `--binary /absolute/path/to/codex-ccline`。

主要目录：

```text
src/
  config.rs       配置解析及支持范围
  snapshot.rs     Codex 会话快照
  metrics.rs      指标与显示口径
  runtime.rs      Git、会话起始时间和缓存
  subagents.rs    精确父子关系、回合生命周期和增量用量
  activity.rs     当前回合任务与最近活动读取
  watch.rs        独立终端监控、任务选择和详情滚动
  updates.rs      本项目发布检查与缓存
  editor.rs       终端配置界面
  mcp.rs          原生状态栏 MCP 服务
  install.rs      安装、注册及卸载
  render/         Codex UI 输出与终端预览
    compact.rs    原生两行多列布局和剩余任务提示
  style/          颜色、图标和文本片段
  widgets/        ccline 仪表与模板组件
examples/         样例快照
tests/            进程级集成测试
```

问题反馈和贡献方式见 [CONTRIBUTING.md](CONTRIBUTING.md)。

## 致谢与许可证

项目复用了 [Haleclipse/CCometixLine](https://github.com/Haleclipse/CCometixLine) 2.0.1 的部分渲染、颜色、图标、仪表、模板及 `Reading` 数据结构，并针对 Codex 的数据和 UI 接口进行了适配。具体范围见 [NOTICE](NOTICE)。

这是独立项目，不是 CCometixLine 或 OpenAI 的官方版本。代码采用 [MIT License](LICENSE)。
