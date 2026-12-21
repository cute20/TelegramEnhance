//! One event loop for the entire lifetime of the app. Drop the actual window,
//! the egui context and the software display surface together on close.
use super::{Desktop, Duration, Event, EventLoop, Instant, TITLE, icon, tray, view};
use egui_software_backend::{BufferMutRef, ColorFieldOrder, EguiSoftwareRender};
use std::{num::NonZeroU32, sync::Arc};
use winit::{
    application::ApplicationHandler,
    dpi::LogicalSize,
    event::WindowEvent,
    event_loop::{ActiveEventLoop, ControlFlow},
    window::{Icon, Window, WindowId},
};

type Error = Box<dyn std::error::Error>;
struct Canvas {
    window: Arc<Window>,
    surface: softbuffer::Surface<Arc<Window>, Arc<Window>>,
    input: egui_winit::State,
    ctx: egui::Context,
    renderer: EguiSoftwareRender,
    repaint: Option<Instant>,
}
impl Canvas {
    fn new(el: &ActiveEventLoop, d: &mut Desktop) -> Result<Self, Error> {
        let logo = icon();
        let attrs = Window::default_attributes()
            .with_title(TITLE)
            .with_window_icon(Some(Icon::from_rgba(logo.rgba, logo.width, logo.height)?))
            .with_inner_size(LogicalSize::new(d.size.x, d.size.y))
            .with_min_inner_size(LogicalSize::new(820., 550.));
        let window = Arc::new(el.create_window(attrs)?);
        let display = softbuffer::Context::new(window.clone())?;
        let surface = softbuffer::Surface::new(&display, window.clone())?;
        let ctx = egui::Context::default();
        view::style(&ctx, d.dark);
        let wake = d.api.wake.clone();
        ctx.set_request_repaint_callback(move |request| {
            if let Some(t) = Instant::now().checked_add(request.delay) {
                wake.send(Event::Redraw(t));
            }
        });
        let input = egui_winit::State::new(
            ctx.clone(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            None,
        );
        d.revalidate();
        window.request_redraw();
        Ok(Self {
            window,
            surface,
            input,
            ctx,
            // Paint directly into the OS buffer. An additional cached tile
            // canvas costs several full window-sized surfaces on high-DPI displays.
            renderer: EguiSoftwareRender::new(ColorFieldOrder::Bgra).with_caching(false),
            repaint: None,
        })
    }
    fn draw(&mut self, d: &mut Desktop) -> Result<(), Error> {
        self.repaint = None;
        let size = self.window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return Ok(());
        };
        let logical = size.to_logical::<f32>(self.window.scale_factor());
        if !self.window.is_maximized() {
            d.size = egui::vec2(logical.width, logical.height);
        }
        let mut raw = self.input.take_egui_input(&self.window);
        egui_winit::update_viewport_info(
            raw.viewports.entry(egui::ViewportId::ROOT).or_default(),
            &self.ctx,
            &self.window,
            false,
        );
        let out = self.ctx.run(raw, |ctx| d.update(ctx));
        self.input
            .handle_platform_output(&self.window, out.platform_output);
        let primitives = self.ctx.tessellate(out.shapes, out.pixels_per_point);
        self.surface.resize(w, h)?;
        let mut frame = self.surface.buffer_mut()?;
        self.renderer.render(
            &mut BufferMutRef::new(
                bytemuck::cast_slice_mut(&mut frame),
                w.get() as usize,
                h.get() as usize,
            ),
            &primitives,
            &out.textures_delta,
            out.pixels_per_point,
        );
        self.window.pre_present_notify();
        frame.present()?;
        Ok(())
    }
}

struct Shell<'a> {
    desk: &'a mut Desktop,
    canvas: Option<Canvas>,
    open: bool,
    error: Option<String>,
}
impl Shell<'_> {
    fn display_error(&mut self, el: &ActiveEventLoop, e: Error) {
        self.canvas = None;
        self.desk.spaces.library.background();
        if self.desk.tray {
            tray::report_display_error(&e.to_string());
        } else {
            self.error = Some(e.to_string());
            el.exit();
        }
    }
    fn finish(&mut self, el: &ActiveEventLoop) {
        // Wait for local draft writes, not an unbounded remote scan.
        let desk = &mut self.desk;
        desk.spaces.download.flush_draft(&mut desk.api);
        if desk.api.local_writes.is_empty() {
            el.exit();
        }
    }
    fn show(&mut self, el: &ActiveEventLoop) {
        if let Some(c) = &self.canvas {
            c.window.set_minimized(false);
            c.window.focus_window();
            c.window.request_redraw();
        } else {
            match Canvas::new(el, self.desk) {
                Ok(c) => self.canvas = Some(c),
                Err(e) => self.display_error(el, e),
            }
        }
    }
    fn close(&mut self, el: &ActiveEventLoop) {
        if !self.desk.tray {
            if tray::confirm_exit() {
                self.desk.quit = true;
                self.finish(el);
            }
            return;
        }
        self.desk.spaces.library.background();
        self.canvas = None;
        self.desk.background();
        self.desk.spaces.download.flush_draft(&mut self.desk.api);
        // Flush any selections still inside the draft debounce interval.
        let wake = self.desk.api.wake.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(500)).await;
            wake.send(Event::Background);
        });
    }
}
impl ApplicationHandler<Event> for Shell<'_> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.open {
            self.open = false;
            self.show(el);
        }
    }
    fn user_event(&mut self, el: &ActiveEventLoop, event: Event) {
        match event {
            Event::Redraw(t) => {
                if let Some(c) = &mut self.canvas {
                    c.repaint = Some(c.repaint.map_or(t, |old| old.min(t)));
                }
            }
            Event::Show => self.show(el),
            event => {
                self.desk.event(event);
                if self.desk.quit {
                    self.finish(el);
                } else if let Some(c) = &self.canvas {
                    c.window.request_redraw();
                } else {
                    self.desk.background();
                }
            }
        }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let Some(c) = self.canvas.as_mut().filter(|c| c.window.id() == id) else {
            return;
        };
        match event {
            WindowEvent::CloseRequested => self.close(el),
            WindowEvent::RedrawRequested => {
                if let Err(e) = c.draw(self.desk) {
                    self.display_error(el, e);
                }
                if self.desk.quit {
                    self.finish(el);
                }
            }
            _ => {
                if c.input.on_window_event(&c.window, &event).repaint {
                    c.window.request_redraw();
                }
            }
        }
    }
    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        el.set_control_flow(ControlFlow::Wait);
        if let Some(c) = &mut self.canvas
            && let Some(t) = c.repaint
        {
            if t <= Instant::now() {
                c.repaint = None;
                c.window.request_redraw();
            } else {
                el.set_control_flow(ControlFlow::WaitUntil(t));
            }
        }
    }
}

pub(super) fn serve(
    desk: &mut Desktop,
    event_loop: EventLoop<Event>,
    hidden: bool,
) -> anyhow::Result<()> {
    let mut shell = Shell {
        open: !hidden || !desk.tray,
        desk,
        canvas: None,
        error: None,
    };
    event_loop.run_app(&mut shell)?;
    if let Some(err) = shell.error {
        anyhow::bail!("原生界面显示失败。{err}")
    }
    Ok(())
}
