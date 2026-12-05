# Mod 与上游的接缝：怎么改、怎么合

这份文档只回答两件事：**新代码该放哪**，以及**同步上游时怎么快速解冲突**。

前提：本项目（`mod` 分支）是上游 `Dreaminko/VRCS` 的模块化扩展版，同时要满足
三个目标——Mod 功能稳定、整体稳定、与上游少冲突。

---

## 1. 接缝分三类

### A 类：独立文件（零冲突风险）

新增文件永远不会冲突，优先往这里放。

- 前端：`apps/desktop/src/mod/**`（当前 55 个文件）
- 内核：`core/src/mod_ext/**`（当前 41 个文件）

**新功能默认放这里。** upstream 文件里只允许出现"一行调用"。

### B 类：可搬运（在上游文件里，但逻辑是自包含的）

特征是：整段逻辑只在 mod 内部被引用，上游不依赖它。这类应该搬进 `mod_ext/`，
上游文件只留调用点。

已完成的样板：`core/src/vrchat_log/watcher.rs`
`518/171 → 356/2`，逻辑搬进 `core/src/mod_ext/vrchat_location.rs`。
代价只是一个可见性词（`fn parse_line` → `pub(crate) fn parse_line`）。

判断能否搬：

```bash
# 符号在文件外的引用数，0 就是纯 mod 代码
grep -rn "符号名" --include=*.rs core/src | grep -v "原文件路径" | wc -l
```

### C 类：不可搬运（真正的功能集成）

逻辑和上游的状态机咬在一起，搬走等于重写上游。**接受现状，靠合并手册兜底。**

当前四个：

| 文件 | +/− | 咬合点 |
|---|---|---|
| `core/src/osc/mod.rs` | 430/58 | 往 `OscEvent` 加变体、加 `is_relay` 字段，20 处插入 |
| `core/src/pipeline/dependencies.rs` | 410/22 | 18 个字段全私有，6 个方法散在 1335 行 impl 里 |
| `core/src/pipeline/mod.rs` | 175/47 | 依赖模块私有的 `PipelineEvent` / `PipelineDetector` |
| `core/src/ocr/desktop_capture.rs` | 151/10 | 与 `start_monitor_capture` 等内部函数咬合 |

**不要为了搬这四处去把上游的字段/类型改成 `pub(crate)`。** 实测算过：换来的是
18 处撒在各处的可见性改动，总冲突面不一定变小，可读性更差。

---

## 2. 同步上游手册

```bash
git fetch upstream
git checkout -b merge/upstream-<版本> mod
git merge --no-ff upstream/main
git diff --name-only --diff-filter=U     # 看冲突文件
```

按下面的对照表解冲突，解完必须跑测试（见第 3 节）。

### 已知冲突的解法（v0.4.8 实测）

| 文件 | 冲突点 | 保留谁 |
|---|---|---|
| `asr/streaming/provider/mod.rs` | `GeminiLiveTranslate::setup` 参数 | 用上游的（带 `resumption_handle`），同时保留 mod 的 `Self::ElevenLabs` 分支 |
| `asr/streaming.rs` | `receive_event` 的 Err 处理 | mod 的 ElevenLabs 空闲断连逻辑作外层，之后接上游的 resumption/goAway |
| `vrchat_log/watcher.rs` | 位置状态机 | 已搬走，理论上不再冲突；若仍冲突，确认上游没新增同名逻辑，整段保留 mod |
| `pipeline/dependencies.rs` | impl 块插入点 | 两边都留（mod 钩子方法 + 上游新增方法） |
| `pipeline/mod.rs` | 音频分支 | mod 的世界音频抑制闸门作外层 `if`，`else` 分支用上游的 VAD 实现 |
| `app/DesktopShell.tsx` | 布局与挂载 | 保留 mod 的无坞布局与 Mod* 组件；上游新增的 `SectionErrorBoundary` 要包回去 |
| `db/conversations.rs` | `create_conversation_with_title` 的新建条件 | 条件是 `subtitle_count > 0 \|\| mod_ext::db::conversations::should_archive_empty_active(...)`，判定逻辑全在 mod_ext；冲突时保留 mod 的 `\|\|` 分支（否则「开启新对话」会复用带旧世界标题的空会话） |

### 解完必做

```bash
cargo test -p vrcs-core --lib        # 本机可跑，不依赖 libclang
npm --workspace apps/desktop run build
```

`cargo check --workspace` 在本机会因 `openvr_sys` 缺 `libclang.dll` 失败。
不用装整套 LLVM，`pip install --target <目录> libclang` 就带了一个 `clang/native/libclang.dll`：

```bash
export LIBCLANG_PATH="<目录>/clang/native"
export CARGO_TARGET_DIR="$(pwd)/.build"
npm --workspace apps/desktop run tauri -- build --features vulkan \
  --config src-tauri/tauri.mod.conf.json --no-sign --bundles nsis
```

`--config tauri.mod.conf.json` 打出来的是**带本地引擎**的包（约 64 MB）；
`tauri.release.conf.json` 是发布用的精简包（约 9 MB，不含引擎）。

---

## 3. 新代码放置规则

1. 新功能 → `mod/` 或 `mod_ext/`，不要直接写进上游文件
2. 必须改上游文件时，改动控制在**一个函数内的几行**，不要整段插入
3. 需要上游的私有类型 → 优先考虑"传参"而不是"改可见性"
4. 需要往上游枚举加变体 → 说明这是 C 类集成，做好合并时会冲突的准备
5. 搬代码时**行为必须逐字保持**，搬完立刻跑测试对比

## 4. 当前债务快照

统计口径：`git diff --numstat upstream/main mod`，排除 `mod/` 和 `mod_ext/`。

- 被改动的非 mod 文件：约 260 个，但绝大多数是 10 行以内的接线
- 真正的大头就上面 C 类那四个 + `DesktopShell.tsx`（183/135）
- `elevenlabs.rs`（261/0）是新增文件，不算债务

下次统计：

```bash
git diff --numstat upstream/main mod -- core/src apps/desktop/src \
  | grep -vE "src/mod/|mod_ext/" | sort -k1,1nr | head -15
```
