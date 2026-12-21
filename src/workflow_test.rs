//! Offline end-to-end desktop workflow using a private stdio pipe.
use crate::app::{App, Remote, Session, now};
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::process::Stdio;
use std::{
    env, fs,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

const SIZE: usize = 1024 * 1024 + 37;
const FILE_ID: i32 = 7;
const NAME: &str = "海岸-01.mp4";

struct OfflineTelegram {
    link: String,
    comment_calls: AtomicUsize,
    completed: AtomicUsize,
}

fn channel() -> Value {
    json!({"id":"-100987654321","title":"海岸摄影","managed":true})
}
fn post() -> Value {
    let ch = channel();
    let msg = (42_i64 << 20).to_string();
    let id = format!("-100987654321:{msg}");
    let file = json!({
        "id":format!("{id}:0"),"part":0,"chatId":ch["id"],"messageId":msg,
        "fileId":FILE_ID,"uniqueId":"sample-video","remoteId":"fixture-remote",
        "kind":"video","name":NAME,"size":SIZE,"thumbnail":false,"date":now(),"zone":"main"
    });
    json!({
        "id":id,"title":"海岸日出","text":"海岸日出 #自然","chatId":ch["id"],"channelTitle":ch["title"],
        "messageId":msg,"main":[file],"managed":true,"complete":true,"date":now()
    })
}

#[cfg(feature = "native-gui")]
pub(crate) fn native_fixture(root: &Path) -> Result<(Arc<App>, Value)> {
    let remote = Arc::new(OfflineTelegram {
        link: "https://t.me/c/987654321/42".into(),
        comment_calls: AtomicUsize::new(0),
        completed: AtomicUsize::new(0),
    });
    Ok((App::new(root.join("data"), remote)?, post()))
}

#[async_trait::async_trait]
impl Remote for OfflineTelegram {
    fn session(&self) -> Result<Session> {
        Ok(("123".into(), 1))
    }
    fn status(&self) -> Value {
        json!({
          "authorized":true,"online":true,"stage":"READY","accountId":"123","generation":1,
          "displayName":"离线测试","apiId":1,"hasApiHash":true,"nativeLoaded":true,
          "proxy":{"type":"DIRECT","host":"","port":0,"username":"","hasPassword":false}
        })
    }
    async fn auth(&self, _: Value) -> Result<Value> {
        bail!("No real authentication in the desktop test")
    }
    async fn read(&self, g: u64, v: Value) -> Result<Value> {
        ensure!(g == 1);
        match v["action"].as_str().unwrap_or_default() {
            "post" => {
                ensure!(
                    v["source"] == self.link
                        || (v["chatId"] == channel()["id"]
                            && v["messageId"] == post()["messageId"]),
                    "The post input was not preserved"
                );
                Ok(post())
            }
            "resolve" => {
                ensure!(v["source"] == "@coast_fixture");
                Ok(channel())
            }
            "history" => {
                let p = post();
                Ok(
                    json!({"channel":channel(),"items":[p],"headMessageId":p["messageId"],"cursor":null,"done":true}),
                )
            }
            "comments" => {
                self.comment_calls.fetch_add(1, Ordering::Relaxed);
                bail!("A main-post-only selection must not read comments")
            }
            "refreshFile" => {
                ensure!(v["media"]["uniqueId"] == "sample-video");
                Ok(post()["main"][0].clone())
            }
            _ => bail!("Unexpected Telegram call"),
        }
    }
    async fn chunk(&self, g: u64, file: i32, offset: i64, count: i32) -> Result<Vec<u8>> {
        ensure!(
            file == FILE_ID
                && g == 1
                && offset >= 0
                && count > 0
                && offset + i64::from(count) <= SIZE as i64
        );
        Ok((offset..offset + i64::from(count))
            .map(|i| (i % 251) as u8)
            .collect())
    }
    async fn finish(&self, g: u64, file: i32, size: i64) -> Result<()> {
        ensure!(file == FILE_ID && g == 1 && size == SIZE as i64);
        self.completed.fetch_add(1, Ordering::Relaxed);
        Ok(())
    }
    async fn cancel(&self, _: u64, _: i32) {}
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[ignore = "requires a built ui/dist, Python Playwright, and Chrome or Chromium"]
async fn desktop_workflow() -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let ui = root.join("ui/dist");
    ensure!(
        ui.join("index.html").is_file(),
        "Run pnpm --dir ui build first"
    );
    let tmp = tempfile::tempdir()?;
    let downloads = tmp.path().join("测试下载");
    fs::create_dir(&downloads)?;
    fs::write(downloads.join(NAME), b"original")?;

    // The optional link stays in the isolated test and only exercises the UI parser and request body.
    let link =
        env::var("TE_TEST_PRIVATE_POST").unwrap_or_else(|_| "https://t.me/c/987654321/42".into());
    let remote = Arc::new(OfflineTelegram {
        link: link.clone(),
        comment_calls: AtomicUsize::new(0),
        completed: AtomicUsize::new(0),
    });
    let app = App::new(tmp.path().join("data"), remote.clone())?;
    app.call(json!({
        "action":"savePrefs","accountId":"123","generation":1,
        "prefs":{"dir":downloads,"dup":"skip","parallel":1,"reserveMb":0,"cacheMb":64}
    }))
    .await?;

    let worker = tokio::spawn(app.clone().worker());
    let monitor = tokio::spawn(app.clone().monitor());
    let result = timeout(Duration::from_secs(90), async {
        let mut child = Command::new(env::var_os("PYTHON").unwrap_or_else(|| "python".into()))
            .arg(root.join("tests/workflow.py"))
            .env("TE_TEST_PRIVATE_POST", link)
            .env("TE_UI_DIST", ui)
            .env("PYTHONUTF8", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()?;
        let mut input = child.stdin.take().context("missing command input")?;
        let mut lines =
            BufReader::new(child.stdout.take().context("missing command output")?).lines();
        while let Some(line) = lines.next_line().await? {
            let request: Value = serde_json::from_str(&line)?;
            let reply = match app.call(request).await {
                Ok(data) => json!({"ok":data}),
                Err(e) => json!({"error":e.to_string()}),
            };
            let mut encoded = serde_json::to_vec(&reply)?;
            encoded.push(b'\n');
            input.write_all(&encoded).await?;
            input.flush().await?;
        }
        ensure!(child.wait().await?.success(), "Desktop workflow failed");
        Ok::<_, anyhow::Error>(())
    })
    .await;

    app.stop();
    timeout(Duration::from_secs(8), worker).await??;
    timeout(Duration::from_secs(8), monitor).await??;
    result.context("Desktop workflow timed out")??;

    assert_eq!(remote.comment_calls.load(Ordering::Relaxed), 0);
    assert_eq!(remote.completed.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read(downloads.join(NAME))?, b"original");
    let saved = fs::read(downloads.join("海岸-01 (1).mp4"))?;
    assert_eq!(saved.len(), SIZE);
    assert!(saved.iter().enumerate().all(|(i, b)| *b == (i % 251) as u8));
    assert_eq!(fs::read_dir(&downloads)?.count(), 2);
    Ok(())
}
