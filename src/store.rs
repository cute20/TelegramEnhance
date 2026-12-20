use anyhow::{Result, ensure};
use redb::{Database, ReadOnlyTable, ReadableDatabase, ReadableTable, Table, TableDefinition};
use serde::{Serialize, de::DeserializeOwned};
use std::{path::Path, sync::Arc};

const DATA: TableDefinition<&str, &[u8]> = TableDefinition::new("workbench-v2");
#[derive(Clone)]
pub struct Store(Arc<Database>);

/// A single account namespace and a consistent snapshot, including secondary indexes.
/// Transactions never span an await, a Telegram call or media I/O.
pub struct Tx<'a> {
    account: &'a str,
    access: Access<'a>,
}
enum Access<'a> {
    Read(ReadOnlyTable<&'static str, &'static [u8]>),
    Write(Table<'a, &'static str, &'static [u8]>),
}
impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        std::fs::create_dir_all(dir)?;
        let this = Self(Arc::new(Database::create(dir.join("workspace.redb"))?));
        this.write("_", |_| Ok(()))?;
        Ok(this)
    }
    pub fn read<T>(&self, account: &str, op: impl FnOnce(&Tx) -> Result<T>) -> Result<T> {
        let t = self.0.begin_read()?;
        op(&Tx {
            account,
            access: Access::Read(t.open_table(DATA)?),
        })
    }
    pub fn write<T>(&self, account: &str, op: impl FnOnce(&mut Tx) -> Result<T>) -> Result<T> {
        let t = self.0.begin_write()?;
        let result = op(&mut Tx {
            account,
            access: Access::Write(t.open_table(DATA)?),
        })?;
        t.commit()?;
        Ok(result)
    }
}
impl Tx<'_> {
    // Read a single snapshot without locking writers or opening user files.
    pub fn inspect(&self, mut report: impl FnMut(usize)) -> Result<serde_json::Value> {
        let Access::Read(t) = &self.access else {
            anyhow::bail!("需要只读检查")
        };
        let prefix = format!("{}:", self.account);
        let end = format!("{};", self.account);
        let mut records = 0;
        let mut batches = 0;
        let mut files = 0;
        for pair in t.range(prefix.as_str()..end.as_str())? {
            let (key, bytes) = pair?;
            let name = &key.value()[prefix.len()..];
            if let Some(id) = name.strip_prefix("batch:") {
                let batch: crate::tasks::Batch = serde_json::from_slice(bytes.value())?;
                let task = self.need::<crate::tasks::Task>("task", id)?;
                ensure!(
                    batch.task.id == id
                        && task.id == id
                        && task.revision == batch.task.revision
                        && task.count == batch.files.len(),
                    "任务详情与批次记录不一致"
                );
                for f in &batch.files {
                    ensure!(
                        f.bytes <= f.size
                            && (f.done()
                                || self.get::<String>("queue", &f.id)?.as_deref() == Some(id)),
                        "下载进度或队列记录不一致"
                    );
                }
                batches += 1;
                files += batch.files.len();
            } else if let Some(id) = name.strip_prefix("task:") {
                ensure!(
                    t.get(self.key("batch", id).as_str())?.is_some(),
                    "批次缺少任务详情"
                );
            } else if name.starts_with("queue:") {
                let id: String = serde_json::from_slice(bytes.value())?;
                ensure!(
                    t.get(self.key("task", &id).as_str())?.is_some(),
                    "队列中缺少所属任务"
                );
            }
            serde_json::from_slice::<serde::de::IgnoredAny>(bytes.value())?;
            records += 1;
            if records % 256 == 0 {
                report(records);
            }
        }
        Ok(serde_json::json!({"records": records, "batches": batches, "files": files}))
    }
    fn key(&self, kind: &str, id: &str) -> String {
        format!("{}:{kind}:{id}", self.account)
    }
    pub fn get<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        let k = self.key(kind, id);
        let bytes = match &self.access {
            Access::Read(t) => t.get(k.as_str())?,
            Access::Write(t) => t.get(k.as_str())?,
        };
        bytes
            .map(|b| Ok(serde_json::from_slice(b.value())?))
            .transpose()
    }
    pub fn need<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<T> {
        self.get(kind, id)?
            .ok_or_else(|| anyhow::anyhow!("当前账号下没有这条记录，请刷新后重试"))
    }
    pub fn list<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        self.take(kind, usize::MAX)
    }
    pub fn take<T: DeserializeOwned>(&self, kind: &str, limit: usize) -> Result<Vec<T>> {
        let prefix = self.key(kind, "");
        let mut upper = prefix.clone();
        upper.pop();
        upper.push(';');
        let bounds = prefix.as_str()..upper.as_str();
        let rows = match &self.access {
            Access::Read(t) => t.range(bounds)?,
            Access::Write(t) => t.range(bounds)?,
        };
        let mut result = Vec::new();
        for row in rows.take(limit) {
            let (_, v) = row?;
            result.push(serde_json::from_slice(v.value())?)
        }
        Ok(result)
    }
    pub fn put<T: Serialize + ?Sized>(&mut self, kind: &str, id: &str, value: &T) -> Result<()> {
        ensure!(!id.is_empty(), "记录标识不能为空");
        let k = self.key(kind, id);
        let Access::Write(t) = &mut self.access else {
            unreachable!()
        };
        let data = serde_json::to_vec(value)?;
        t.insert(k.as_str(), data.as_slice())?;
        Ok(())
    }
    pub fn del(&mut self, kind: &str, id: &str) -> Result<()> {
        let k = self.key(kind, id);
        let Access::Write(t) = &mut self.access else {
            unreachable!()
        };
        t.remove(k.as_str())?;
        Ok(())
    }
}
