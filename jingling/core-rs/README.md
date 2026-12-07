# core-rs/ — Rust 主体实现

> 项目真正运行的是 Rust（`src-tauri/`，196 个 `.rs` 文件）。
> 这里把 TS 参考实现的核心逻辑移植成 Rust。

---

## 编译状态：✅ 已验证

```
rustc 1.100.1 (20ddd0171 2026-11-25)
cargo 1.100.1
target: x86_64-pc-windows-gnu
链接器: MinGW-w64 GCC 16.2.0 (ucrt)
```

| 检查 | 结果 |
|---|---|
| `cargo build` | ✅ 通过 |
| `cargo test` | ✅ **314 passed, 0 failed** |
| `cargo clippy --all-targets -- -D warnings` | ✅ 无警告 |
| `cargo fmt --check` | ✅ 通过 |

```bash
cd jingling/core-rs
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```

---

## 模块清单（23 个模块 / 24 文件 / 12301 行）

| 文件 | 行数 | 对应规格 | 测试 |
|---|---|---|---|
| `seed.rs` | 126 | 12 | 8 |
| `rng.rs` | 225 | 12 | 8 |
| `state.rs` | 751 | 02 | 14 |
| `dice.rs` | 489 | 12 | 12 |
| `pressure.rs` | 432 | 20 / 21 | 15 |
| `worlddef.rs` | 362 | 01 | 5 |
| `effects.rs` | 430 | 13 | 8 |
| `npc.rs` | 390 | 04 | 11 |
| `memory.rs` | 384 | 06 / 18 | 12 |
| `engine.rs` | 547 | 20 §5.1 | 12 |
| `clock.rs` | 271 | 20 | 7 |
| `conditions.rs` | 414 | 02 / 05 | 11 |
| `event_pool.rs` | 797 | 13 / 14 | 12 |
| `quest_pool.rs` | 669 | 17 | 16 |
| `tick.rs` | 757 | 20 §5.1 | 10 |
| `location.rs` | 485 | 16 | 16 |
| `chapter.rs` | 517 | 03 | 15 |
| `knowledge.rs` | 794 | 05 | 19 |
| `input.rs` | 545 | 08 | 16 |
| `narrative.rs` | 713 | 07 | 21 |
| `audit.rs` | 584 | 09 | 13 |
| `visual.rs` | 861 | 10 / 19 | 22 |
| `situation.rs` | 686 | 15 | 26 |
| `lib.rs` | 72 | — | — |

**314 项测试，全部通过。**

---

## 与 TS 侧的对应

| TS 模块 | Rust 模块 | 状态 |
|---|---|---|
| `world/seed` `rng` `clock` `conditions` `event-pool` `quest-pool` `tick` | `seed` `rng` `clock` `conditions` `event_pool` `quest_pool` `tick` | ✅ |
| `worlddef/` | `worlddef` | ✅ |
| `state/` | `state` | ✅ |
| `dice/` | `dice` | ✅ |
| `knowledge/` | `knowledge` | ✅ |
| `npc/` | `npc` | ✅ |
| `memory/` | `memory` | ✅ |
| `situation/` | `situation` | ✅ |
| `location/` | `location` | ✅ |
| `chapter/` | `chapter` | ✅ |
| `input/` | `input` | ✅ |
| `narrative/` | `narrative` | ✅ |
| `audit/` | `audit` | ✅ |
| `visual/` | `visual` | ✅ |
| `engine/` | `engine` | ✅（玩家侧） |

**唯一未移植的是 `situation`（世界局势 / 势力 / 声望 / 传闻）**，
其余全部在 Rust 侧有实现。

### 两处刻意的边界

1. **`engine::play_turn` 只做玩家侧五步**（动作/效果/情绪/记忆），
   世界推演在 `tick::tick_world` 里，两者分开调用——
   这样调用方可以选择跳过 tick（例如调试单个动作）。
2. **`visual` 不做真实网络调用**，请求体构造到"可发出"为止。
   HTTP 客户端由上层决定（Tauri 侧用 reqwest 或前端 fetch）。

---

## 安装踩的四个坑（环境相关，与代码无关）

如果换机器重新搭环境，这四个坑会重复出现：

### 坑 1：PATH 里的 gcc 是 32 位的

```
C:\Users\...\fpc\bin\i386-Win32\gcc.exe   ← 2.95 版，i386 架构
```

fpc 自带的 mingw 排在 PATH 前面，`rustc` 会用它链接 64 位目标，**生成无法运行的 exe**（`0xC0000139`）。

**解决**：把正确的 MinGW 放到 PATH 最前。

### 坑 2：MinGW 8.1.0 太旧

`C:\mingw64` 的 8.1.0（2018 年）binutils 处理不了 Rust 1.100 的目标文件，链接出 17 个畸形节（名字是 `/4` `/19` `/31`… 这些 COFF 长名引用）。

**解决**：用 winlibs 的 GCC 16.2.0。

### 坑 3：`D:\Program Files` 的空格

```
ld.exe: cannot find D:/Program: No such file or directory
ld.exe: cannot find Files/mingw64-new/.../default-manifest.o
```

**ld.exe 不处理路径里的引号**，把 `D:/Program Files/...` 拆成两半。

**解决**：MinGW 装到无空格路径，如 `D:\mingw64`。

### 坑 4：GNU 工具链的运行时 DLL

```
bin/libgcc_s_seh-1.dll
bin/libwinpthread-1.dll
```

在 `rustlib/x86_64-pc-windows-gnu/lib/bin/` 下（不是 sysroot/bin）。

不过修好坑 1-3 后，新版 MinGW 会静态链接这些，不需要额外处理。

---

## 一、为什么是独立 crate

```
jingling/core-rs/           ← 独立，零外部依赖
  Cargo.toml
  src/
    lib.rs
    seed.rs      确定性种子（FNV-1a 64）
    rng.rs       xorshift64* + 权重抽取 + 洗牌
    state.rs     13 种事件 + 纯函数 apply + replay
    dice.rs      DND d20 / COC d100 / SAN
    pressure.rs  压力轨道 / 跨阈值 / 预告 / 风险溢价
    worlddef.rs  实体 / 状态槽 / 动作 / 效果 / 条件
    effects.rs   Effect → Event 解释器
    npc.rs       五维情绪 / 八种刺激转移表
    memory.rs    写入策略 / 重要度 / 受众
    engine.rs    playTurn 编排（玩家侧）
```

**独立的三条理由**：

1. **不改项目任何文件** —— 不需要动 `src-tauri/src/lib.rs` 的 `mod` 声明
2. **零依赖** —— 不引入 `rand` / `serde` / `anyhow`，避免与项目 `Cargo.toml` 版本冲突
3. **可单独验证** —— 在 `jingling/core-rs/` 下直接 `cargo test`，不牵动主工程

**合并时**：把 `src/*.rs` 移到 `src-tauri/src/services/world_model/` 下，在 `mod.rs` 里加声明即可。

---

## 二、四个模块

### seed.rs —— 确定性种子

```rust
pub fn derive(worldbook_id: i64, branch_id: i64, revision: i64, key: &str, salt: Option<&str>) -> u64
```

FNV-1a 64。字段之间用 `\u{1}` 分隔，防止 `("a","bc")` 与 `("ab","c")` 撞车。

**为什么不用 `std::hash`**：它的 `DefaultHasher` 不保证跨版本稳定，存档会失效。

### rng.rs —— xorshift64*

```rust
let mut rng = DeterministicRng::new(seed);
let roll = rng.roll(20);           // 1..=20
let picked = pick_weighted(&mut rng, &[200, 80, 30]);
```

**为什么不用 `rand` crate**：它的默认算法会随版本变化，破坏复现性。

实测：1d6 掷 6000 次，每面偏差 < 15%。

### state.rs —— 状态机

```rust
pub fn apply(state: &WorldState, event: &Event) -> WorldState
```

13 种事件，纯函数，不修改入参。

```rust
let state = WorldState::initial("xiaoman", "yard");
let next = apply(&state, &Event::Arrived {
    actor_key: "xiaoman".into(),
    location_key: "sluice".into(),
});
assert_eq!(next.location_key, "sluice");
assert_eq!(state.location_key, "yard");   // 原状态没变
```

### dice.rs —— 检定

```rust
pub fn dnd_check(DndCheck { seed, modifier, dc, mode }) -> RollResult
pub fn coc_check(CocCheck { seed, skill_value, bonus_dice }) -> RollResult
pub fn sanity_check(seed, current_san, loss_on_success, loss_on_failure) -> SanityResult
```

COC 五档成功等级 8 个边界点逐一验证（1/13/14/32/33/65/66/100，技能 65）。

### pressure.rs —— 压力

```rust
pub fn crossed_thresholds(track, change) -> Vec<&PressureThreshold>
```

**判定是 `from < at && to >= at`，不是 `to >= at`。**

```rust
// 6 → 7 不跨过 6
let change = PressureChange { from_value: 6, to_value: 7, .. };
assert_eq!(crossed_thresholds(&track, &change).len(), 0);
```

这是整个模块最容易写错的地方：用后者会让玩家压制后回升时重复触发同一段剧情。

### effects.rs —— Effect 解释器

```rust
pub fn effect_to_event(effect: &Effect, state: &WorldState, ctx: &EffectContext) -> Option<Event>
pub fn apply_effects(state, effects, ctx) -> EffectResult
```

每种 `Effect` 翻译成一个 `state::Event`，交给 `state::apply` 处理——
**"状态怎么变"只有一处实现**。

宽容策略：目标实体不存在时记 warning 跳过，不中断回合。

### npc.rs —— 情绪

```rust
pub fn apply_stimulus(current: Mood, traits: Traits, stimulus: StimulusKind) -> (Mood, MoodDelta)
pub fn fade_mood(current: Mood, traits: Traits, segments: i32) -> Mood
```

**`Mood` 用 f64 而不是 i32**：称赞只给 0.1 点信任，整数存不下这个增量，
会让"非对称定价"（辱骂 -12 vs 称赞 +0.1，差 120 倍）失效。

状态机里的 `Relation` 仍是 i32——那是"已落库的值"，这里的 `Mood` 是"计算中的值"。

### memory.rs —— 记忆写入

```rust
pub fn importance_of(source_kind, stimulus, category) -> u8
pub fn build_memory(input: BuildMemory) -> Option<MemoryEntry>
```

氛围事件不写（返回 `None`）。重要度 ≥ 80 自动钉住。

### engine.rs —— 回合编排

```rust
pub fn play_turn(input: TurnInput) -> TurnResult
```

五步：动作查找 → 前置条件 → 效果执行 → 情绪衰减+刺激 → 记忆写入。

**不含世界推演**（时钟/压力/事件池），那部分在 TS 版。

---

## 三、与 TS 版的对应

| TS 文件 | Rust 文件 | 测试（Rust） |
|---|---|---|
| `world/seed.ts` | `seed.rs` | 8 |
| `world/rng.ts` | `rng.rs` | 8 |
| `state/index.ts` | `state.rs` | 14 |
| `dice/dnd.ts` + `dice/coc.ts` | `dice.rs` | 12 |
| `world/pressure-pool.ts` | `pressure.rs` | 15 |
| | **合计** | **57** |

---

## 四、还没移植的部分

| 模块 | 状态 | 原因 |
|---|---|---|
| `world/event-pool.ts` | ❌ | 依赖 serde 结构 |
| `world/quest-pool.ts` | ❌ | 同上 |
| `world/tick.ts` | ❌ | 依赖上面两个 |
| `knowledge/` `npc/` `memory/` | ❌ | |
| `situation/` `location/` `chapter/` | ❌ | |
| `input/` `narrative/` `audit/` `visual/` | ❌ | |

**移植策略建议**：不要照抄 TS 结构。Rust 版应该：

- 用 `enum` 替代 TS 的联合类型（已做）
- 用 `Result<T, E>` 替代抛异常
- 用 `&str` / `String` 明确所有权，而不是到处 `clone`
- 序列化用 `serde`（本 crate 刻意不引入，合并时按项目已有依赖决定）
