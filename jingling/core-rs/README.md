# core-rs/ — Rust 主体实现

> 项目真正运行的是 Rust（`src-tauri/`，196 个 `.rs` 文件）。
> 这里把 TS 参考实现的核心逻辑移植成 Rust。

---

## ⚠️ 先说清楚：这个 crate 没有编译过

开发环境**没有 Rust 工具链**：

```
rustc   : 未安装
cargo   : 未安装
rustup  : 未安装
```

所以这个 crate 的状态是：

| 项 | 状态 |
|---|---|
| 代码结构 | ✅ 完整 |
| 逻辑正确性 | 🟡 与已通过 860 项测试的 TS 版同构 |
| **能否编译** | ❌ **未验证** |
| 测试能否通过 | ❌ **未运行** |

**合并前必须先跑：**

```bash
cd jingling/core-rs
cargo test
```

出现的编译错误请优先按 Rust 标准修，不要怀疑设计——设计部分在 TS 版里已经跑过 860 项测试。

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

### pressure.rs —— 压力

```rust
pub fn crossed_thresholds(track, change) -> Vec<&PressureThreshold>
```

**判定是 `from < at && to >= at`，不是 `to >= at`。**

这是整个模块最容易写错的地方：用后者会让玩家压制后回升时重复触发同一段剧情。

```rust
// 6 → 7 不跨过 6
let change = PressureChange { from_value: 6, to_value: 7, ... };
assert_eq!(crossed_thresholds(&track, &change).len(), 0);
```

---

## 三、与 TS 版的对应

| TS 文件 | Rust 文件 | 测试数（TS） |
|---|---|---|
| `world/seed.ts` | `seed.rs` | 8 |
| `world/rng.ts` | `rng.rs` | 8 |
| `state/index.ts` | `state.rs` | 42 |
| `dice/dnd.ts` + `dice/coc.ts` | `dice.rs` | 67 |
| `world/pressure-pool.ts` | `pressure.rs` | 20 |

Rust 版每个文件末尾都有 `#[cfg(test)]` 模块，测试用例与 TS 版对齐。

---

## 四、还没移植的部分

| 模块 | 状态 | 原因 |
|---|---|---|
| `world/event-pool.ts` | ❌ 未移植 | 依赖大量 serde 结构 |
| `world/quest-pool.ts` | ❌ 未移植 | 同上 |
| `world/tick.ts` | ❌ 未移植 | 依赖上面两个 |
| `knowledge/` | ❌ 未移植 | |
| `npc/` | ❌ 未移植 | |
| `memory/` | ❌ 未移植 | |
| `situation/` | ❌ 未移植 | |
| `location/` | ❌ 未移植 | |
| `chapter/` | ❌ 未移植 | |
| `input/` | ❌ 未移植 | |
| `narrative/` | ❌ 未移植 | |
| `audit/` | ❌ 未移植 | |
| `visual/` | ❌ 未移植 | |

**移植策略建议**：不要照抄 TS 结构。Rust 版应该：

- 用 `enum` 替代 TS 的联合类型（已做）
- 用 `Result<T, E>` 替代抛异常
- 用 `&str` / `String` 明确所有权，而不是到处 `clone`
- 序列化用 `serde`（本 crate 刻意不引入，合并时按项目已有依赖决定）

---

## 五、合并检查清单

```bash
# 1. 编译
cd jingling/core-rs && cargo build

# 2. 测试
cargo test

# 3. 严格检查
cargo clippy -- -D warnings

# 4. 格式化
cargo fmt --check
```

四条全过再考虑合并。**目前一条都没跑过。**
