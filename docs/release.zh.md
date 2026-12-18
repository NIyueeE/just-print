# 发布

> [English](release.md) | 简体中文

已发布的基线是 `v0.5.0`。发布下一个版本 = 一次审查 + 一次标签推送:

```bash
just tag                 # 发布审查,然后创建本地 vX.Y.Z 标签
git push origin vX.Y.Z   # 这才是真正的发布动作
```

`just tag` 从 `Cargo.toml` 读取版本,运行 `githooks/pre-tag`,只有审查通过才
创建 annotated 标签。如果你手工创建标签,`githooks/pre-push` 仍会对每个
`v*` 标签运行审查,`.github/workflows/release.yml` 也会在远端重新校验同一组
约束。

标签应指向包含最终发布状态的 commit。标签之后推送的文档 commit 不属于该
release。

Just Print 只支持 Linux,只交付一个 OCI 镜像。发布目标写在
`.github/targets.json`(`linux/amd64`);不发布独立二进制归档。运行时镜像由
CI、本地开发与发布共用的 `just image` recipe 构建。

## 标签审查

`githooks/pre-tag` 是对发布状态的短审查。它在 `just tag` 创建本地标签之前
运行,也在 `githooks/pre-push` 处理推送里的每个 `v*` 标签时运行。推送路径
审查的是标签的 commit,不是工作树,所以重推旧标签审查的是那个标签的状态。
只想审查、不创建标签时用 `just tag-check`。

| 检查 | 拒绝什么 |
|------|----------|
| 标签名 ↔ `Cargo.toml` 版本;`Cargo.lock` 同步 | 标签声明的版本与代码不一致 |
| `CHANGELOG.md` 里恰好一个带日期的 `## [x.y.z] - YYYY-MM-DD` 小节、有正文、`[Unreleased]` 为空 | 缺失、重复、无日期或为空的小节 |
| 工作树干净、标签不存在(仅本地 `just tag`) | 会漏掉未提交状态的标签,或已经存在的标签 |
| 人工清单 | 没有机械检查,由人/agent 审阅 changelog、docs 和 `just check` 结果 |

只推标签时,本地审查完就停。被标记 commit 的重检查在它推分支时已经跑过,
远端工作流不依赖这段历史。它证明标签的 commit 在 `main` 上,用 `--locked`
校验 `Cargo.lock`,并在构建任何产物之前重跑 `just verify` 和 `just deps`。
从未合并的 commit 或红的树切出的标签会在这里失败。

## 容器镜像(GHCR)

发布构建完整运行时镜像,配方在 `Containerfile`:Bun 构建前端,Rust 构建后端,
最后的 Debian 阶段包含 CUPS、LibreOffice 与字体。`just image` 是本地、CI 和
release 镜像 job 共用的 recipe:构建镜像并端到端运行 `scripts/smoke.sh`。CI 在
每次代码改动上运行它,所以坏掉的 Containerfile 或镜像入口会在发布前暴露。

镜像推送到 `ghcr.io/<owner>/<repo>`,带发布标签;只有稳定版发布才额外推
`latest`。预发布标签(`vX.Y.Z-rc.N`)会标记为 GitHub prerelease,且不移动
`latest`,与 release 本身一致。OCI `org.opencontainers.image.source` label 会把
包链接到仓库。推送前,发布 job 用 Trivy 扫描镜像,遇到未修复的 HIGH/CRITICAL
漏洞即失败。

GHCR 包的可见性是仓库设置:首次推送会创建 private 包。如果要公开发布,在包
设置里改成 public。

镜像 job 在 draft release 发布之前运行。它失败时,GitHub Release 会保持 draft。

## 发布产物

发布工作流是 draft 优先、标签驱动的:

- `release.yml` 从匹配的 `CHANGELOG.md` 小节提取说明,并在构建任何东西之前
  创建 draft release;
- `sbom` 为 Rust 依赖图生成 CycloneDX SBOM,并把 `sbom.cdx.json` 附到 draft;
- `image` 构建并 smoke test 运行时镜像、扫描它、推送到 GHCR、记录
  `image-digest.txt`,并让 GitHub Release 保持 draft;
- `attest` 为 SBOM、镜像摘要文件和 GHCR 镜像创建 GitHub build-provenance
  attestations;
- `publish` 在受保护的 `release` environment 中运行,只有到这里才公开 draft。

镜像、扫描、SBOM 或 attestation 任一步失败都会留下 draft,不会出现残缺的
公开 release。

## 测试构建(不是发布)

`.github/workflows/test-build.yml` 为选定 commit 构建并 smoke test 容器镜像,
不创建 release。在 Actions 页手动触发(**Test build → Run workflow**),选择
`ref`(完整 commit SHA、分支或标签)和 `targets`(`linux`)。镜像会导出成
artifact,保留 7 天,绝不会作为 Release 发布。发布仍然由标签驱动。

## 注意事项

- 发布说明来自 `CHANGELOG.md`(Keep a Changelog 格式)。开发中的改动先记在
  `## [Unreleased]` 小节,打标签前把它移进带日期的
  `## [x.y.z] - YYYY-MM-DD` 小节。只有恰好一个带日期且有正文的小节,并且
  `[Unreleased]` 为空时,发布才会继续。重复的空小节会发布空说明,所以检查
  要求恰好一个小节。
- 标签必须与 `Cargo.toml` 一致。`githooks/pre-tag` 在本地检查,
  `release.yml` 在标签上再检查一次;`Cargo.toml` 里的版本是唯一来源。前端
  package 不再单独携带版本。
- 发布是 draft 优先。打标签先创建 draft release;SBOM、镜像摘要、provenance
  与容器镜像都挂在 draft 上,最后才由 `publish` job 公开发布。镜像或
  attestation 失败只会留下 draft,不会出现残缺的公开 release。
- 权限按 job 分配。发布 job 需要 `contents: write`;镜像 job 需要
  `packages: write`;preflight job 只读。attestation job 需要 `id-token: write`
  与 `attestations: write`。
- SBOM job 用 CycloneDX 生成 `sbom.cdx.json`,并上传到 draft。attestation
  job 下载全部发布产物,为 SBOM 和镜像摘要生成 GitHub build provenance,并为
  GHCR 镜像摘要生成 attestation。
- `publish` job 在 release environment(名为 `release`)中运行。该
  environment 要求人工批准后才能公开 release;在仓库设置里调整 reviewer
  列表。job 开始前,draft 与所有产物已经就绪。
- 构建失败重跑:在 Actions 页面直接 re-run。re-run 不会修改已经公开的
  release。如果 draft 已经不存在,再删除并重推标签
  (`git push origin :vX.Y.Z`)。删除标签只允许用于修复失败的发布。
- 要验证某个 commit 而不发布,用上面的测试构建;不要把发布标签当构建测试。
