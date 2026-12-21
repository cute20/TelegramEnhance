//! Drive the actual native panels against an isolated Telegram fixture.
use super::*;
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};

fn text_shapes(shapes: &[egui::ClippedPrimitive]) -> usize {
    shapes
        .iter()
        .map(|s| match &s.primitive {
            egui::epaint::Primitive::Mesh(m) => m.vertices.len(),
            _ => 0,
        })
        .sum()
}
fn texts(shape: &egui::Shape, labels: &mut Vec<String>) {
    match shape {
        egui::Shape::Text(t) => labels.push(t.galley.text().to_owned()),
        egui::Shape::Vec(v) => v.iter().for_each(|s| texts(s, labels)),
        _ => {}
    }
}

#[tokio::test]
async fn native_workspace_and_session_reset() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (core, post) = crate::workflow_test::native_fixture(tmp.path())?;
    let prefs = json!({"dir":tmp.path().join("Downloads"),"dup":"skip","parallel":2,"reserveMb":0,"cacheMb":64});
    let (send, mut recv) = tokio::sync::mpsc::unbounded_channel();
    let wake = Wake(Arc::new(move |e| {
        let _ = send.send(e);
    }));
    let mut d = Desktop {
        dark: false,
        compact: false,
        tray: true,
        quit: false,
        verified: false,
        spaces: Workspace::default(),
        next_status: Instant::now(),
        size: egui::vec2(1220., 810.),
        api: Api {
            active_scan: String::new(),
            core: core.clone(),
            status: Value::Null,
            serial: 0,
            pending: HashMap::new(),
            local_writes: HashSet::new(),
            ready: HashMap::new(),
            wake,
            toast: None,
            jump: None,
        },
    };
    d.revalidate();
    d.event(recv.recv().await.unwrap());
    assert!(d.verified);
    for input in [
        json!({"action":"savePrefs","prefs":prefs}),
        json!({"action":"import","posts":[post]}),
        json!({"action":"create","operationId":uuid::Uuid::new_v4().to_string(),"title":"海岸日出","dir":prefs["dir"],"dup":"skip","source":"海岸摄影","media":post["main"]}),
    ] {
        assert!(d.api.send("test", input.clone()));
        assert!(!d.api.send("test", input));
        d.event(recv.recv().await.unwrap());
        d.api.take("test").unwrap().map_err(anyhow::Error::msg)?;
    }
    d.revalidate();
    d.event(recv.recv().await.unwrap());
    let ctx = egui::Context::default();
    view::style(&ctx, false);
    let mut raster = EguiSoftwareRender::new(ColorFieldOrder::Rgba).with_caching(false);
    let mut buf = vec![[0u8; 4]; 1220 * 810];
    for (page, name, expected) in [
        (Page::Library, "library", "海岸日出"),
        (Page::Tasks, "tasks", "海岸日出"),
        (Page::Download, "download", "主帖链接"),
        (Page::Rules, "rules", "新建订阅"),
        (Page::Settings, "settings", "下载偏好"),
    ] {
        d.spaces.page = page;
        let mut labels = Vec::new();
        for _ in 0..4 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, d.size)),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| d.update(ctx));
            labels.clear();
            for shape in &out.shapes {
                texts(&shape.shape, &mut labels);
            }
            let primitives = ctx.tessellate(out.shapes, out.pixels_per_point);
            assert!(text_shapes(&primitives) > 100);
            raster.render(
                &mut BufferMutRef::new(&mut buf, 1220, 810),
                &primitives,
                &out.textures_delta,
                1.,
            );
            while !d.api.pending.is_empty() {
                let result = tokio::time::timeout(Duration::from_secs(5), recv.recv()).await?;
                d.event(result.unwrap());
            }
        }
        if std::env::var_os("NATIVE_TEST_SCREENSHOTS").is_some() {
            let dir =
                std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("target/native-preview");
            fs::create_dir_all(&dir)?;
            image::save_buffer(
                dir.join(format!("{name}.png")),
                bytemuck::cast_slice(&buf),
                1220,
                810,
                image::ColorType::Rgba8,
            )?;
        }
        assert!(
            labels.iter().any(|t| t.contains(expected)),
            "{name}: {labels:?}"
        );
    }
    d.api.pending.insert("stale".into(), 400);
    d.api.pending.insert("desk.status".into(), 401);
    d.event(Event::Reply(
        401,
        "desk.status".into(),
        Ok(json!({"generation":99,"authorized":false})),
    ));
    d.event(Event::Reply(400, "stale".into(), Ok(post)));
    assert!(d.api.take("stale").is_none() && d.spaces.page == Page::Library);
    Ok(())
}
