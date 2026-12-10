# 参与贡献

欢迎通过 [Issues](https://github.com/pengts/codex-ccline/issues) 反馈问题、讨论功能，或提交 Pull Request。

## 问题反馈

为了便于复现，请说明：

- 操作系统与架构、Codex CLI 版本、`codex-ccline --version`。
- 期望的显示效果与实际效果，以及最小复现步骤。
- 相关显示配置和错误信息；新会话、恢复会话或切换会话是否都会发生。
- 涉及时长或 Git 时，`sqlite3` / `git` 是否在 Codex 运行环境的 `PATH` 中。

示例可以使用 [examples/snapshot.json](examples/snapshot.json) 修改得到。通常不需要提供完整聊天记录、认证文件或数据库。

## 本地开发

构建要求、安装方式和目录说明见 [README](README.md)。在仓库根目录运行：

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

Python 3.11+、Git 和 `sqlite3` 仅用于集成测试或相应运行功能。集成测试使用临时目录，不修改日常 Codex 配置。预览命令如下：

```sh
./target/release/codex-ccline preview --config ./config.toml
./target/release/codex-ccline preview --config ./config.toml --json
```

## 修改原则

- 一次修改聚焦一个问题，保留项目现有风格；不要顺带调整无关模块。
- 新指标先说明数据来源、计算方式和缺失数据时的行为。当前上下文 token、累计 token、缓存读取 token 是不同指标。
- 不用零值、默认结果或猜测值隐藏无效输入。配置错误、读取失败、无法满足的业务规则应明确暴露。
- 常驻服务中避免重复启动渲染进程；本地数据读取要按需执行。修改缓存或刷新机制时，说明对 CPU、内存和 I/O 的影响。
- Codex 原生布局受宿主版本和窗口空间限制。新增布局能力时写明最低版本，并提供实际终端验证情况。
- 修改复用的 ccline 代码时保留作者声明；变更复用范围时同步更新 [NOTICE](NOTICE)。

## 提交 Pull Request

先从 `main` 创建工作分支。提交说明应包含解决的问题、用户可见变化和验证结果。界面改动可附终端截图或明确标注为样例的文本预览。

修复数据口径、会话切换或错误处理时，请增加能复现问题的测试。纯文档修改核对命令、链接和描述即可。新增或改变用户配置时同步更新 README 和示例配置。

对于新的皮肤、配置界面、平台支持或数据来源，建议先开 Issue 讨论范围。尚未验证的平台或接口能力应如实标注。
