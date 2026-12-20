//! One synchronous TDLib download request per file, even when the caller writes
//! many independent chunks. Only confirmed contiguous bytes reach the caller.
use super::{Telegram, native::Pending};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::time::sleep;

const STALL: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(180);

pub(super) struct Transfer {
    start: i64,
    receipt: Mutex<Receipt>,
}
enum Receipt {
    Pending(Pending),
    Complete(Value),
    Failed,
}

impl Transfer {
    fn receipt(&self) -> Result<Option<Value>> {
        let mut state = self.receipt.lock().unwrap();
        match &mut *state {
            Receipt::Complete(file) => Ok(Some(file.clone())),
            Receipt::Failed => bail!("此前的 Telegram 下载请求已经失败。"),
            Receipt::Pending(request) => match request.poll() {
                Ok(Some(file)) => {
                    *state = Receipt::Complete(file.clone());
                    Ok(Some(file))
                }
                Ok(None) => Ok(None),
                Err(e) => {
                    *state = Receipt::Failed;
                    Err(e)
                }
            },
        }
    }
}

fn confirm(file: &Value, id: i32, start: i64, size: i64) -> Result<()> {
    ensure!(
        file["@type"] == "file" && file["id"] == id && file["size"] == size,
        "Telegram 最终回执与下载文件不匹配。"
    );
    let local = &file["local"];
    if local["is_downloading_completed"] != true {
        let from = local["download_offset"]
            .as_i64()
            .context("Telegram 未确认缓存起点。")?;
        let prefix = local["downloaded_prefix_size"]
            .as_i64()
            .context("Telegram 未确认已下载字节范围。")?;
        ensure!(
            from >= 0 && from <= start && from.checked_add(prefix) == Some(size),
            "Telegram 未确认文件剩余部分已下载完成。"
        );
    }
    Ok(())
}

fn decode(data: Value, count: i32) -> Result<Vec<u8>> {
    ensure!(data["@type"] == "data", "Telegram 未返回文件内容。");
    let bytes = STANDARD
        .decode(data["data"].as_str().context("Telegram 文件数据为空。")?)
        .context("Telegram 文件内容格式不正确。")?;
    ensure!(
        bytes.len() == count as usize,
        "Telegram 本次返回的文件片段长度与预期不符。"
    );
    Ok(bytes)
}

impl Telegram {
    fn transfer(&self, generation: u64, id: i32, start: i64) -> Result<Arc<Transfer>> {
        let client = self.current(generation)?;
        let mut downloads = self.downloads.lock().unwrap();
        if let Some(transfer) = downloads.get(&(generation, id)) {
            ensure!(
                start >= transfer.start,
                "文件下载位置已经变化，请暂停后重新继续。"
            );
            return Ok(transfer.clone());
        }
        let request = client.begin(json!({"@type":"downloadFile","file_id":id,"priority":1,
            "offset":start,"limit":0,"synchronous":true}))?;
        let transfer = Arc::new(Transfer {
            start,
            receipt: Mutex::new(Receipt::Pending(request)),
        });
        downloads.insert((generation, id), transfer.clone());
        Ok(transfer)
    }

    fn owns(&self, generation: u64, id: i32, transfer: &Arc<Transfer>) -> Result<()> {
        self.current(generation)?;
        ensure!(
            self.downloads
                .lock()
                .unwrap()
                .get(&(generation, id))
                .is_some_and(|t| Arc::ptr_eq(t, transfer)),
            "本次下载已停止。"
        );
        Ok(())
    }

    pub async fn chunk(
        &self,
        generation: u64,
        id: i32,
        offset: i64,
        count: i32,
    ) -> Result<Vec<u8>> {
        ensure!(
            id > 0 && offset >= 0 && count > 0 && offset.checked_add(count as i64).is_some(),
            "文件读取范围无效。"
        );
        let transfer = self.transfer(generation, id, offset)?;
        let mut last_growth = Instant::now();
        let mut observed = 0;
        loop {
            self.owns(generation, id, &transfer)?;
            let receipt = transfer.receipt()?;
            if let Some(file) = receipt.as_ref() {
                ensure!(
                    file["id"] == id
                        && file["size"]
                            .as_i64()
                            .is_some_and(|size| size >= offset + i64::from(count)),
                    "Telegram 文件身份或大小已变化。"
                );
            }
            let data = self
                .query(
                    generation,
                    json!({"@type":"getFileDownloadedPrefixSize","file_id":id,"offset":offset}),
                )
                .await?;
            let prefix = data["size"]
                .as_i64()
                .context("未能取得 Telegram 下载进度。")?;
            if prefix >= i64::from(count) {
                break;
            }
            if receipt.is_some() {
                bail!("Telegram 缓存内容不完整，已保留本机断点。");
            }
            if prefix > observed {
                observed = prefix;
                last_growth = Instant::now();
            }
            ensure!(
                last_growth.elapsed() < STALL,
                "Telegram 下载已停滞超过两分钟，请检查网络后重试。"
            );
            sleep(POLL).await;
        }
        let part = self
            .query(
                generation,
                json!({"@type":"readFilePart","file_id":id,"offset":offset,"count":count}),
            )
            .await?;
        self.owns(generation, id, &transfer)?;
        transfer.receipt()?;
        decode(part, count)
    }

    pub async fn finish(&self, generation: u64, id: i32, size: i64) -> Result<()> {
        ensure!(id > 0 && size > 0, "下载文件标识或大小无效。");
        // A restart can preserve a full but unpublished checkpoint. Re-request
        // only the tail in that case to obtain an authoritative final receipt.
        let transfer = self.transfer(generation, id, size - 1)?;
        let started = Instant::now();
        let file = loop {
            self.owns(generation, id, &transfer)?;
            if let Some(file) = transfer.receipt()? {
                break file;
            }
            ensure!(
                started.elapsed() < STALL,
                "Telegram 最终下载回执等待超时，本机断点已保留。"
            );
            sleep(POLL).await;
        };
        confirm(&file, id, transfer.start, size)?;
        let client = self.current(generation)?;
        let path = file["local"]["path"].as_str().map(std::path::Path::new);
        let cache = self.root.join("telegram/cache");
        let owned = file["local"]["can_be_deleted"] == true
            && path.is_some_and(|p| {
                p.starts_with(&cache)
                    && !p.components().any(|c| c == std::path::Component::ParentDir)
            });
        let mut downloads = self.downloads.lock().unwrap();
        ensure!(
            downloads
                .get(&(generation, id))
                .is_some_and(|t| Arc::ptr_eq(t, &transfer)),
            "本次下载已停止。"
        );
        if owned {
            // Only release this app's private TDLib copy. The application has
            // already written its own bytes; cleanup is never a success receipt.
            let _ = client.begin(json!({"@type":"deleteFile","file_id":id}));
        }
        downloads.remove(&(generation, id));
        Ok(())
    }

    pub async fn cancel(&self, generation: u64, id: i32) {
        let Ok(client) = self.current(generation) else {
            return;
        };
        let request = {
            let mut downloads = self.downloads.lock().unwrap();
            if downloads.remove(&(generation, id)).is_none() {
                return;
            }
            // Submit cancellation before a new task can start the same file.
            client.begin(json!({"@type":"cancelDownloadFile","file_id":id,"only_if_pending":false}))
        };
        if let Ok(pending) = request {
            let _ = pending.wait(Duration::from_secs(5)).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resumed_download_needs_all_remaining_bytes() {
        let mut file = json!({"@type":"file","id":7,"size":400,"local":{"download_offset":200,"downloaded_prefix_size":200}});
        assert!(confirm(&file, 7, 201, 400).is_ok());
        assert!(confirm(&file, 7, 199, 400).is_err());
        assert!(confirm(&file, 8, 210, 400).is_err());
        assert!(confirm(&file, 7, 210, 401).is_err());
        file["local"]["downloaded_prefix_size"] = json!(199);
        assert!(confirm(&file, 7, 200, 400).is_err());
        file["local"]["is_downloading_completed"] = json!(true);
        assert!(confirm(&file, 7, 0, 400).is_ok());
    }

    #[test]
    fn exact_nonempty_chunk_only() {
        let data = json!({"@type":"data","data":STANDARD.encode(b"test")});
        assert_eq!(decode(data.clone(), 4).unwrap(), b"test");
        assert!(decode(data, 5).is_err());
        assert!(decode(json!({"@type":"data","data":"%"}), 1).is_err());
        assert!(decode(json!({"@type":"error","message":"no"}), 1).is_err());
    }
}
