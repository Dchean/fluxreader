> **写入契约**：只登记已复现的工程教训；每条写清规则、错因和可核验硬防线，最多十二条。
> **格式**：条目按首次登记日期更新，标题固定为 `## <N>. <标题> — Seen <次数>× <YYYY-MM-DD>`。

# 防坑教训

## 1. 缺字段不等于空集合 — Seen 3× 2026-12-18
- **规则**：只有显式空数组才表示权威空集，字段缺失必须报错。
- **错因**：Fever 缺字段或短页被误折为空集合，会清除本地记录或伪造远端确认。
- **Done right**：`src-tauri/src/sync/fever_pull.rs` 保留可辨识错误，`fever_pull` 回归覆盖缺字段与失败语义。

## 2. 旧失败不能覆盖新操作 — Seen 3× 2026-12-18
- **规则**：乐观写入回滚同时比较字段版本与在途前沿，不能只比较值。
- **错因**：用户先改回旧值时，迟到失败无法区分新操作并覆盖当前状态。
- **Done right**：`src/store/optimisticArticleState.ts` 维护条目字段版本与写前沿，`tools/frontend-tests/` 覆盖乱序回写。

## 3. 正文旧响应不能复活已清除记录 — Seen 3× 2026-12-18
- **规则**：正文回填必须同时确认记录仍存在、版本戳未变且请求仍归当前命令。
- **错因**：删除时丢弃失效戳后，旧读取响应可以重新写入正文。
- **Done right**：`src/store/bodyCache.ts` 保留清除态与版本戳，`tools/frontend-tests/` 锁定迟到结果拒绝。

## 4. 凭据失败不能降级为明文 — Seen 2× 2026-12-18
- **规则**：加密或解密失败返回错误，不写明文，也不当成未配置。
- **错因**：把密文前缀当幂等判断会误将合法用户输入当密文。
- **Done right**：`src-tauri/src/credentials.rs` 的 DPAPI 失败关闭由 `src-tauri/tests/credential_safety_e2e.rs` 回归锁定。

## 5. 测试替身不能宽于生产语义 — Seen 3× 2026-12-18
- **规则**：夹具和 mock 必须表达生产协议字段、响应与状态迁移。
- **错因**：替身接受错误字段或不真实响应会让测试绿色但线上失败。
- **Done right**：`src-tauri/tests/` 集成夹具与 `tools/component-tests/` 按真实输入语义断言。

## 6. 未加载不等于终态 — Seen 2× 2026-12-18
- **规则**：空列表显式区分加载中；逐文章异步状态按 ID 管理。
- **错因**：未加载被误显示为空态，全局忙碌布尔跨文章切换后会卡住。
- **Done right**：`src/store/slices/ai.ts` 管理加载与逐 ID 状态，`tools/component-tests/ai-lifecycle.test.mjs` 锁定界面生命周期。

## 7. 长任务在安全点交接 — Seen 1× 2026-12-18
- **规则**：出现反复重读、混淆新旧要求或工具错误时，先冻结工作区并明确单一写入者。
- **错因**：会话压缩不等于新上下文，两个调度者可能覆盖彼此的修改。
- **Done right**：`.agents/state.md` 固定唯一入口，根 `AGENTS.md` 明确接手顺序和保护脏工作区要求。

## 8. Cargo Windows 临时目录必须可写 — Seen 1× 2026-12-18
- **规则**：运行 Rust 门禁时将 `TEMP`、`TMP` 与资源编译器指向当前可写隔离环境。
- **错因**：受限系统临时目录会让 `llvm-rc` 或 `clang-cl` 无法创建文件，错误表象像源码构建失败。
- **Done right**：`AGENTS.md` 记录隔离构建前置条件，Rust CI job 在 `windows-latest` 独立执行 fmt、check、clippy 与 test。

## 9. 嵌套浮层 Escape 必须按显式层级派发 — Seen 1× 2026-12-18
- **规则**：嵌套浮层的 Escape 不能依靠焦点包含判断或裸挂载顺序，必须使用带显式层级优先级的共享浮层栈。
- **错因**：焦点可能落在浮层外，挂载先后也不等于视觉与交互层级，导致 Escape 关闭了错误浮层。
- **Done right**：`src/ui/overlayStack.ts` 提供有序共享栈，`tools/component-tests/ui-primitives.test.mjs` 覆盖层级优先关闭。
