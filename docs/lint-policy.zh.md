# Lint 策略

> [English](lint-policy.md) | 简体中文

在 `Cargo.toml` 的 `[lints]` 表中声明:

| Lint | 级别 |
|------|------|
| `unsafe_code` | forbid |
| `missing_docs` | deny |
| `non_ascii_idents` | forbid |
| `warnings` | deny |
| clippy `all` | deny |
| clippy `pedantic` | deny |
| clippy `cargo` | deny |
| clippy `multiple_crate_versions` | allow |
| clippy `unwrap_used` / `expect_used` | deny |
| clippy `panic` | deny |
| clippy `indexing_slicing` | deny |

pre-push 与 CI 链还会传入 `-D warnings`,清单本身也把 warning 设为 deny,所以
任何 lint 警告都会变成硬错误。`multiple_crate_versions` 之所以放行,是因为
IPP/rustls 依赖树同时带入两个版本的 `tower-http`,应用层无法收敛上游持有的
版本。前端另有自己的严格检查:`tsc -b`、带 `jsx-a11y` 的 ESLint、Prettier
与 Vitest 都包含在 `just verify` 中。

## 前端

前端与 Rust 后端按同一标准要求:

- TypeScript 开启 `strict`、`noUncheckedIndexedAccess`、`noImplicitOverride`、
  `noPropertyAccessFromIndexSignature`、`noUnusedLocals`、`noUnusedParameters`、
  `noFallthroughCasesInSwitch`、`allowUnreachableCode: false` 与
  `allowUnusedLabels: false`。
- ESLint 运行带类型信息的 `strictTypeChecked` 与 `stylisticTypeChecked`
  预设、严格的 `jsx-a11y`,并把显式 `any`、非空断言、悬空/误用 Promise、
  不安全取值、多余条件、`console`、`alert` 与不完整 switch 设为 error。
- 规则放行与 Rust 同一纪律:不做全局放松;内联 disable 必须范围最小、写明
  原因,且只用于真实误报(例如闭包回调里被修改的标志位)。

## 放行

先修代码。放行是最后手段,而且只作用于代码。

- 不要通过修改 `[lints]`、hook 或 CI 来"让错误消失"。唯一清单级放松
  `multiple_crate_versions` 已在 `Cargo.toml` 对应 lint 旁写明原因。
- 放行范围限于单条语句或单个函数,并且必须写一行原因注释。优先使用
  `#[expect(clippy::lint_name)]`:lint 不再触发时它会开始警告,可以避免过期
  的放行。也可以退回 `#[allow(clippy::lint_name)]`。
- 不要使用模块级 `#![allow(...)]` 或 crate 级放松。
- 只有两种情况可以放行:确实无法避免的用法,或上游误报,例如宏、生成代码
  或依赖审计噪音。

同一套规则适用于其他所有检查门(machete、audit、deny、docs-sync 以及以后
新增的检查)。完整规则见 [AGENTS.md](../AGENTS.md)。
