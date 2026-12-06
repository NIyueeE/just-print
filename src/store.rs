//! 内存文件存储：引用计数 + TTL 清理，服务重启后全部失效。
//!
//! 打印任务本身由 CUPS 排队与跟踪，这里只管理上传转换后的临时 PDF。

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// 已上传文件记录。
#[derive(Debug)]
pub struct FileRecord {
    /// 转换后的 PDF 路径。
    pub path: PathBuf,
    /// 原始文件名。
    pub name: String,
    /// 转换后 PDF 的字节数。
    pub size: u64,
    /// 创建时间。
    pub created_at: Instant,
    /// 引用计数：正在提交打印的任务与正在预览的请求各占一个引用。
    pub references: usize,
}

/// 预览/打印文件引用；析构时自动归还引用计数。
#[derive(Debug)]
pub struct FileGuard {
    store: Arc<FileStore>,
    id: String,
    path: PathBuf,
    name: String,
    released: bool,
}

impl FileGuard {
    /// 被引用文件的路径。
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// 原始文件名。
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

impl Drop for FileGuard {
    fn drop(&mut self) {
        if !self.released {
            self.store.release(&self.id);
        }
    }
}

/// 文件存储：id → 记录，带引用计数、TTL 清理与总字节上限。
#[derive(Debug)]
pub struct FileStore {
    inner: Mutex<HashMap<String, FileRecord>>,
    capacity_bytes: u64,
    capacity_entries: usize,
}

impl Default for FileStore {
    fn default() -> Self {
        Self::with_limits(u64::MAX, usize::MAX)
    }
}

impl FileStore {
    /// 以总字节与文件数两个上限构造。
    #[must_use]
    pub fn with_limits(capacity_bytes: u64, capacity_entries: usize) -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            capacity_bytes,
            capacity_entries,
        }
    }

    /// 登记一个新文件（引用计数为 0），忽略容量错误。
    ///
    /// 生产代码应使用 [`FileStore::try_insert`] 并把容量错误转成可重试响应；
    /// 此方法只保留给测试。
    #[cfg(test)]
    pub fn insert(&self, id: String, name: String, path: PathBuf, size: u64) {
        let _ = self.try_insert(id, name, path, size);
    }

    /// 在总字节上限内登记文件；超限时不改变存储并返回 `false`。
    #[must_use]
    pub fn try_insert(&self, id: String, name: String, path: PathBuf, size: u64) -> bool {
        let mut inner = self.lock();
        // 条数上限：字节预算对只有 5 字节的「PDF」几乎不设防（1 GiB 能塞下两亿
        // 条记录），而每条记录在内存里都有几百字节，必须单独封顶。
        if inner.len() >= self.capacity_entries {
            return false;
        }
        let used = inner
            .values()
            .try_fold(0_u64, |total, record| total.checked_add(record.size))
            .unwrap_or(u64::MAX);
        if used.saturating_add(size) > self.capacity_bytes {
            return false;
        }
        inner.insert(
            id,
            FileRecord {
                path,
                name,
                size,
                created_at: Instant::now(),
                references: 0,
            },
        );
        true
    }

    /// 移除一个无引用的文件记录并返回其路径。
    ///
    /// 文件仍被打印或预览引用时返回 `None`（由调用方决定冲突语义）。
    pub fn remove(&self, id: &str) -> Option<PathBuf> {
        let mut inner = self.lock();
        let references = inner.get(id).map(|record| record.references)?;
        if references > 0 {
            return None;
        }
        inner.remove(id).map(|record| record.path)
    }

    /// 文件是否存在。
    #[must_use]
    pub fn contains(&self, id: &str) -> bool {
        self.lock().contains_key(id)
    }

    /// 返回登记的原始文件名。
    #[must_use]
    pub fn name(&self, id: &str) -> Option<String> {
        self.lock().get(id).map(|record| record.name.clone())
    }

    /// 当前登记的文件数。
    #[must_use]
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    /// 当前登记文件的总字节数。
    #[must_use]
    pub fn total_bytes(&self) -> u64 {
        self.lock().values().map(|record| record.size).sum()
    }

    /// 增加引用计数并返回 RAII 引用；文件不存在时返回 `None`。
    #[must_use]
    pub fn guard(self: &Arc<Self>, id: &str) -> Option<FileGuard> {
        let mut inner = self.lock();
        let record = inner.get_mut(id)?;
        record.references += 1;
        Some(FileGuard {
            store: Arc::clone(self),
            id: id.to_string(),
            path: record.path.clone(),
            name: record.name.clone(),
            released: false,
        })
    }

    /// 归还一个引用计数。
    pub fn release(&self, id: &str) {
        if let Some(record) = self.lock().get_mut(id) {
            record.references = record.references.saturating_sub(1);
        }
    }

    /// 清理临时目录里「未登记进本存储、且已超过 `ttl`」的残留文件与目录，
    /// 返回清理数量。
    ///
    /// 上传请求可能在写入或转换途中被客户端断开/请求超时中断，此前的部分产物
    /// （上传源文件、`LibreOffice` 配置目录等）从未登记进这里，TTL 清理看不到
    /// 它们；长时间运行的容器会因此持续占用磁盘。按 mtime 兜底回收：mtime 在
    /// TTL 之内的内容一律保留，因此不会误删正在处理的产物。
    pub fn cleanup_orphans(&self, dir: &Path, ttl: Duration) -> usize {
        let keep: HashSet<PathBuf> = self
            .lock()
            .values()
            .map(|record| record.path.clone())
            .collect();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return 0;
        };
        let mut removed = 0;
        for entry in entries.flatten() {
            let path = entry.path();
            if keep.contains(&path) {
                continue;
            }
            // `DirEntry::metadata` 不跟随符号链接：符号链接按文件删除。
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let Ok(modified) = metadata.modified() else {
                continue;
            };
            let Ok(age) = std::time::SystemTime::now().duration_since(modified) else {
                continue;
            };
            if age < ttl {
                continue;
            }
            let outcome = if metadata.is_dir() {
                std::fs::remove_dir_all(&path)
            } else {
                std::fs::remove_file(&path)
            };
            if outcome.is_ok() {
                removed += 1;
            }
        }
        removed
    }

    /// 清理无引用且超过 TTL 的文件，返回删除数量。
    pub fn cleanup(&self, ttl: Duration) -> usize {
        let mut paths = Vec::new();
        {
            let mut inner = self.lock();
            let now = Instant::now();
            inner.retain(|_, record| {
                if record.references == 0 && now.duration_since(record.created_at) >= ttl {
                    paths.push(record.path.clone());
                    false
                } else {
                    true
                }
            });
        }
        let removed = paths.len();
        for path in paths {
            let _ = std::fs::remove_file(&path);
        }
        removed
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, FileRecord>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use super::FileStore;

    fn store() -> Arc<FileStore> {
        Arc::new(FileStore::default())
    }

    #[test]
    fn guard_blocks_removal_and_cleanup_until_released() {
        let store = store();
        let path = std::env::temp_dir().join("jp-store-test.pdf");
        store.insert("f1".to_string(), "a.pdf".to_string(), path.clone(), 10);

        let guard = store.guard("f1");
        assert!(guard.is_some(), "存在的文件应能取到引用");
        assert!(store.remove("f1").is_none(), "持有引用的文件不能删除");
        assert_eq!(
            store.cleanup(Duration::ZERO),
            0,
            "持有引用的文件不应被 TTL 清理"
        );
        drop(guard);
        assert_eq!(
            store.remove("f1"),
            Some(path),
            "释放引用后应允许删除并返回路径"
        );
        assert!(!store.contains("f1"));
    }

    #[test]
    fn cleanup_removes_only_expired_unreferenced_files() {
        let store = store();
        store.insert(
            "old".to_string(),
            "old.pdf".to_string(),
            std::env::temp_dir().join("jp-store-old.pdf"),
            1,
        );
        store.insert(
            "new".to_string(),
            "new.pdf".to_string(),
            std::env::temp_dir().join("jp-store-new.pdf"),
            1,
        );
        // 人为把 old 的创建时间推到过去（记录字段仅测试可写）。
        {
            let mut inner = store.lock();
            if let Some(record) = inner.get_mut("old") {
                record.created_at = Instant::now()
                    .checked_sub(Duration::from_secs(120))
                    .unwrap_or(record.created_at);
            }
        }
        assert_eq!(
            store.cleanup(Duration::from_secs(60)),
            1,
            "只应清理过期文件"
        );
        assert!(store.contains("new"), "未过期文件必须保留");
        assert!(!store.contains("old"));
    }

    /// 把目录项的修改时间推到过去，模拟被中断请求留下的旧残留。
    fn age_entry(path: &std::path::Path, seconds: u64) {
        let Ok(file) = std::fs::File::open(path) else {
            return;
        };
        let now = std::time::SystemTime::now();
        let when = now.checked_sub(Duration::from_secs(seconds)).unwrap_or(now);
        let _ = file.set_modified(when);
    }

    #[test]
    fn cleanup_orphans_removes_only_stale_unregistered_entries() {
        // 回归：上传途中被中断（客户端断开 / 请求超时）会留下未登记的源文件与
        // LibreOffice 配置目录，普通 TTL 清理看不到它们，磁盘只增不减。
        let store = store();
        let dir = std::env::temp_dir().join(format!("just-print-orphan-{}", crate::ids::new_id()));
        assert!(std::fs::create_dir_all(&dir).is_ok());
        let registered = dir.join("keep.pdf");
        let orphan = dir.join("orphan.pdf");
        let fresh = dir.join("fresh.pdf");
        let profile = dir.join("lo-profile-abcd");
        assert!(std::fs::write(&registered, b"%PDF-1.4").is_ok());
        assert!(std::fs::write(&orphan, b"%PDF-1.4").is_ok());
        assert!(std::fs::write(&fresh, b"%PDF-1.4").is_ok());
        assert!(std::fs::create_dir_all(&profile).is_ok());
        assert!(std::fs::write(profile.join("lock"), b"x").is_ok());
        store.insert(
            "f1".to_string(),
            "keep.pdf".to_string(),
            registered.clone(),
            8,
        );
        age_entry(&orphan, 600);
        age_entry(&profile, 600);

        assert_eq!(
            store.cleanup_orphans(&dir, Duration::from_secs(60)),
            2,
            "只应清理过期且未登记的残留"
        );
        assert!(registered.exists(), "已登记文件必须保留");
        assert!(fresh.exists(), "未过期的新文件必须保留");
        assert!(!orphan.exists(), "过期的未登记残留应被清理");
        assert!(!profile.exists(), "过期的残留目录应被清理");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn capacity_rejects_new_files_without_evicting_existing_ones() {
        let store = FileStore::with_limits(10, usize::MAX);
        assert!(store.try_insert(
            "a".to_string(),
            "a.pdf".to_string(),
            std::env::temp_dir().join("a.pdf"),
            6,
        ));
        assert!(
            !store.try_insert(
                "b".to_string(),
                "b.pdf".to_string(),
                std::env::temp_dir().join("b.pdf"),
                5,
            ),
            "超限文件不应登记"
        );
        assert!(store.contains("a"), "已有文件不得被淘汰");
        assert_eq!(store.total_bytes(), 6);
    }

    #[test]
    fn entry_count_cap_rejects_new_files() {
        let store = FileStore::with_limits(u64::MAX, 2);
        for id in ["a", "b"] {
            assert!(store.try_insert(
                id.to_string(),
                format!("{id}.pdf"),
                std::env::temp_dir().join(format!("{id}.pdf")),
                5,
            ));
        }
        assert!(
            !store.try_insert(
                "c".to_string(),
                "c.pdf".to_string(),
                std::env::temp_dir().join("c.pdf"),
                5,
            ),
            "超出条数上限的文件不应登记"
        );
        assert_eq!(store.len(), 2);
        assert!(store.contains("a"), "已有文件不得被淘汰");
    }

    #[test]
    fn guard_of_missing_file_is_none() {
        let store = store();
        assert!(store.guard("nope").is_none());
        assert!(store.remove("nope").is_none());
        assert_eq!(store.cleanup(Duration::ZERO), 0);
    }

    #[test]
    fn release_is_saturating_and_counts_bytes() {
        let store = store();
        store.insert(
            "f1".to_string(),
            "a.pdf".to_string(),
            std::env::temp_dir().join("jp-store-bytes.pdf"),
            7,
        );
        store.insert(
            "f2".to_string(),
            "b.pdf".to_string(),
            std::env::temp_dir().join("jp-store-bytes2.pdf"),
            5,
        );
        assert_eq!(store.len(), 2);
        assert_eq!(store.total_bytes(), 12);
        // 未持引用就 release 不应下溢成巨大的引用计数。
        store.release("f1");
        assert!(store.remove("f1").is_some(), "无引用文件仍可删除");
        assert_eq!(store.len(), 1);
    }
}
