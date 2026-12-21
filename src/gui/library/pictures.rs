//! Only visible covers have textures. The Rust thumbnail store is the disk
//! cache. Don't keep a second copy of every thumbnail in the GUI.
use super::{Api, V};
use base64::{Engine, engine::general_purpose::STANDARD};
use egui::{self, Align2, Color32, FontId, Rect, Sense, TextureHandle, Ui, pos2, vec2};
use image::{ImageReader, Limits};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    sync::mpsc,
    time::Duration,
};

const SLOTS: [&str; 3] = ["lib.thumb0", "lib.thumb1", "lib.thumb2"];

#[derive(Default)]
pub(super) struct Pictures {
    cache: HashMap<String, Option<TextureHandle>>,
    visible: HashSet<String>,
    pending: [Option<String>; SLOTS.len()],
    decoder: Option<Decoder>,
}

// One worker, bounded by the same three slots as the IPC requests. A slot
// stays occupied until the decoded pixels have been uploaded or discarded.
struct Decoder {
    send: mpsc::Sender<(usize, V, bool)>,
    done: mpsc::Receiver<(usize, Option<egui::ColorImage>)>,
}

fn decode(value: &V, large: bool) -> Option<egui::ColorImage> {
    let (header, encoded) = value["dataUrl"].as_str()?.split_once(',')?;
    if !matches!(
        header,
        "data:image/jpeg;base64" | "data:image/png;base64" | "data:image/webp;base64"
    ) || encoded.len() > 2_796_204
    {
        return None;
    }
    let data = STANDARD.decode(encoded).ok()?;
    let mut reader = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    limits.max_alloc = Some(32 * 1024 * 1024);
    reader.limits(limits);
    let mut image = reader.decode().ok()?;
    let bound = if large { 1280 } else { 448 };
    if image.width().max(image.height()) > bound {
        image = image.thumbnail(bound, bound);
    }
    let rgba = image.into_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

impl Decoder {
    fn new(ctx: egui::Context) -> Self {
        let (send, jobs) = mpsc::channel();
        let (results, done) = mpsc::channel();
        std::thread::spawn(move || {
            while let Ok((slot, data, large)) = jobs.recv() {
                if results.send((slot, decode(&data, large))).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
        });
        Self { send, done }
    }
}

impl Pictures {
    pub(super) fn discard_replies(api: &mut Api) {
        for key in SLOTS {
            api.take(key);
        }
    }

    pub(super) fn begin(&mut self, ctx: &egui::Context, api: &mut Api) {
        for (i, slot) in SLOTS.iter().enumerate() {
            let Some(reply) = api.take(slot) else {
                continue;
            };
            let Some(key) = &self.pending[i] else {
                continue;
            };
            if self.visible.contains(key) {
                if let Ok(value) = reply {
                    let worker = self
                        .decoder
                        .get_or_insert_with(|| Decoder::new(ctx.clone()));
                    if worker
                        .send
                        .send((i, value, key.starts_with("big:")))
                        .is_ok()
                    {
                        continue;
                    }
                }
                self.cache.insert(key.clone(), None);
            }
            self.pending[i] = None;
        }
        if let Some(worker) = &self.decoder {
            while let Ok((i, image)) = worker.done.try_recv() {
                if let Some(key) = self.pending[i].take()
                    && self.visible.contains(&key)
                {
                    let tex = image.map(|image| {
                        ctx.load_texture("media", image, egui::TextureOptions::LINEAR)
                    });
                    self.cache.insert(key, tex);
                }
            }
        }
        self.visible.clear();
    }
    pub(super) fn end(&mut self) {
        self.cache.retain(|k, _| self.visible.contains(k));
    }

    pub(super) fn draw(
        &mut self,
        ui: &mut Ui,
        api: &mut Api,
        file: &V,
        size: egui::Vec2,
        viewer: bool,
    ) -> egui::Response {
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        if !ui.is_rect_visible(rect) {
            return response;
        }
        let response = response.on_hover_cursor(if viewer {
            egui::CursorIcon::ZoomIn
        } else {
            egui::CursorIcon::PointingHand
        });
        let large = viewer && file["kind"] == "photo";
        let mut message = if file.is_null() {
            "文字主帖"
        } else {
            "暂无预览"
        };
        if file["sourceDeleted"] != true && (large || file["thumbnail"] == true) {
            let key = format!(
                "{}:{}",
                if large { "big" } else { "cover" },
                json!([
                    file["chatId"],
                    file["id"],
                    file["uniqueId"],
                    file["remoteId"],
                    file["size"]
                ])
            );
            self.visible.insert(key.clone());
            if let Some(tex) = self.cache.get(&key) {
                if let Some(texture) = tex {
                    let (rect, uv) = fit(rect, texture.size_vec2(), viewer);
                    egui::Image::new((texture.id(), rect.size()))
                        .uv(uv)
                        .corner_radius(if viewer { 0.0 } else { 9.0 })
                        .paint_at(ui, rect);
                    return response;
                }
                message = "预览暂不可用";
            } else {
                message = "正在加载…";
                if !self.pending.iter().flatten().any(|k| k == &key)
                    && let Some(i) =
                        (0..SLOTS.len()).find(|&i| self.pending[i].is_none() && !api.busy(SLOTS[i]))
                    && api.send(
                        SLOTS[i],
                        json!({"action":"thumbnail","media":file,"large":large}),
                    )
                {
                    self.pending[i] = Some(key);
                }
                ui.ctx().request_repaint_after(Duration::from_millis(100));
            }
        }
        let fill = ui.visuals().faint_bg_color;
        ui.painter().rect_filled(rect, 9.0, fill);
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            message,
            FontId::proportional(14.),
            ui.visuals().weak_text_color(),
        );
        response
    }
}

fn fit(rect: Rect, image: egui::Vec2, viewer: bool) -> (Rect, Rect) {
    let unit = Rect::from_min_max(pos2(0., 0.), pos2(1., 1.));
    let ratio = rect.size() / image;
    if viewer {
        (
            Rect::from_center_size(rect.center(), image * ratio.min_elem()),
            unit,
        )
    } else {
        (
            rect,
            Rect::from_center_size(unit.center(), ratio / ratio.max_elem()),
        )
    }
}

pub(super) fn badge(ui: &Ui, rect: Rect, label: &str, top: bool) {
    let shape =
        ui.painter()
            .layout_no_wrap(label.into(), FontId::proportional(12.), Color32::WHITE);
    let size = shape.size() + vec2(14., 7.);
    let pos = if top {
        rect.min + vec2(8., 8.)
    } else {
        rect.max - size - vec2(8., 8.)
    };
    let fill = if top {
        Color32::from_rgb(44, 97, 211)
    } else {
        Color32::from_black_alpha(170)
    };
    ui.painter()
        .rect_filled(Rect::from_min_size(pos, size), 6., fill);
    ui.painter()
        .galley(pos + vec2(7., 3.), shape, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn covers_crop_but_viewer_contains_the_entire_image() {
        let frame = Rect::from_min_size(pos2(0., 0.), vec2(180., 120.));
        let (r, uv) = fit(frame, vec2(240., 80.), false);
        assert_eq!(r, frame);
        assert_eq!(uv.min, pos2(0.25, 0.0));
        assert_eq!(uv.max, pos2(0.75, 1.0));
        let (r, uv) = fit(frame, vec2(240., 80.), true);
        assert_eq!(r.size(), vec2(180., 60.));
        assert_eq!(uv.size(), vec2(1., 1.));
    }
    #[test]
    fn malformed_or_non_image_preview_is_not_rendered() {
        assert!(decode(&json!({"dataUrl":"data:image/png;base64,QQ=="}), false).is_none());
        assert!(decode(&json!({"dataUrl":"data:text/html;base64,QQ=="}), false).is_none());
    }
}
