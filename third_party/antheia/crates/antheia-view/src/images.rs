//! Modified by QiNote 2026-12-30. One shared, lazy image worker. Only pixels
//! near the viewport are cached. Keep the dimensions for off-screen layout.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, mpsc};

use antheia_engine::typeset::{ImageSlot, Item};

use crate::editor::{DocEditor, PAD_TOP};

const PREVIEW_BYTES: usize = 24 << 20;
const SCALED_BYTES: usize = 8 << 20;
const MAX_VISIBLE: usize = 128;
const MARGIN: f32 = 200.0;

pub struct Img {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<Vec<u8>>,
}

impl Img {
    fn new(image: image::RgbaImage) -> Self {
        Self {
            width: image.width(),
            height: image.height(),
            rgba: Arc::new(image.into_raw()),
        }
    }
}

enum Msg {
    Loaded(PathBuf, Result<(Img, ImageSlot), String>),
    Scaled(PathBuf, Img),
}

type Job = Box<dyn FnOnce() + Send>;
type ImageSizes = HashMap<PathBuf, HashSet<(u32, u32)>>;

// Bounded across rapid tab switches, too. If the queue is occupied, the
// current worker wakes the UI when it completes, then we try the new view.
fn submit(job: Job) -> bool {
    static QUEUE: OnceLock<Option<mpsc::SyncSender<Job>>> = OnceLock::new();
    let sender = QUEUE.get_or_init(|| {
        let (send, recv) = mpsc::sync_channel::<Job>(1);
        std::thread::Builder::new()
            .name("image".into())
            .spawn(move || {
                for job in recv {
                    job();
                }
            })
            .ok()?;
        Some(send)
    });
    sender.as_ref().is_some_and(|s| s.try_send(job).is_ok())
}

#[derive(Default)]
pub struct ImageStore {
    ready: HashMap<PathBuf, Img>,
    scaled: HashMap<PathBuf, HashMap<(u32, u32), Img>>,
    done: Arc<Mutex<Vec<Msg>>>,
    active: bool,
    has_images: bool,
}

impl ImageStore {
    pub fn get(&self, path: &Path) -> Option<&Img> {
        self.ready.get(path)
    }

    pub(crate) fn draw(
        &self,
        frame: &mut cpui::Frame<'_>,
        path: &Path,
        rect: cpui::Rect,
        clip: cpui::Rect,
    ) -> bool {
        let Some(img) = self.get(path) else {
            return false;
        };
        let s = frame.scale();
        let (pw, ph) = (
            (rect.w * s).round().max(1.0) as u32,
            (rect.h * s).round().max(1.0) as u32,
        );
        if pw == img.width && ph == img.height {
            frame.pixels((rect.x, rect.y), pw, ph, &img.rgba, clip);
        } else if let Some(sc) = self.scaled.get(path).and_then(|sizes| sizes.get(&(pw, ph))) {
            frame.pixels((rect.x, rect.y), pw, ph, &sc.rgba, clip);
        } else {
            frame.pixels_scaled(rect, img.width, img.height, &img.rgba, clip);
        }
        true
    }

    // Reserve room for at least a small preview of every visible picture.
    fn preview_side(&self, missing: usize) -> u32 {
        const MIN: usize = 96;
        let used: usize = self.ready.values().map(|img| img.rgba.len()).sum();
        let spare_slots = MAX_VISIBLE.saturating_sub(self.ready.len() + missing);
        let free = PREVIEW_BYTES.saturating_sub(used + spare_slots * MIN * MIN * 4);
        let pixels = free / (4 * missing.max(1));
        ((pixels as f64).sqrt() as u32).min(antheia_media::MAX_SIDE)
    }

    fn scaled_bytes(&self) -> usize {
        self.scaled
            .values()
            .flat_map(|v| v.values())
            .map(|i| i.rgba.len())
            .sum()
    }

    fn retain_scaled(&mut self, valid: &ImageSizes) {
        self.scaled.retain(|path, cached| {
            let Some(sizes) = valid.get(path) else {
                return false;
            };
            cached.retain(|size, _| sizes.contains(size));
            !cached.is_empty()
        });
    }

    fn accept_scaled(&mut self, path: PathBuf, img: Img, valid: &ImageSizes) -> bool {
        let size = (img.width, img.height);
        if !valid.get(&path).is_some_and(|sizes| sizes.contains(&size))
            || self.scaled_bytes() + img.rgba.len() > SCALED_BYTES
        {
            return false;
        }
        self.scaled.entry(path).or_default().insert(size, img);
        true
    }
}

impl DocEditor {
    fn schedule_image(&mut self, path: PathBuf, job: impl FnOnce(&Path) -> Msg + Send + 'static) {
        let done = Arc::downgrade(&self.images.done);
        let waker = self.waker.clone();
        self.images.active = submit(Box::new(move || {
            // Don't retain or decode images for an editor that was closed.
            if done.strong_count() > 0 {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| job(&path)))
                    .unwrap_or_else(|_| Msg::Loaded(path, Err("无法解码图片".into())));
                if let Some(done) = done.upgrade() {
                    done.lock().unwrap().push(result);
                }
            }
            if let Some(waker) = waker {
                waker.wake();
            }
        }));
    }

    pub(crate) fn pump_images(&mut self, scale: f32) -> bool {
        self.images.has_images |= !self.engine.take_wanted().is_empty();
        let done = std::mem::take(&mut *self.images.done.lock().unwrap());
        let changed = !done.is_empty();
        if !changed && (!self.images.has_images || self.images.active) {
            return false;
        }
        self.images.active = false;
        let valid = self.current_image_sizes(scale);
        self.images.ready.retain(|path, _| valid.contains_key(path));
        self.images.retain_scaled(&valid);
        let mut relayout = false;
        for msg in done {
            match msg {
                Msg::Loaded(path, result) => {
                    if !valid.contains_key(&path) {
                        continue;
                    }
                    let slot = match result {
                        Ok((img, slot)) => {
                            self.images.ready.insert(path.clone(), img);
                            slot
                        }
                        Err(_) => ImageSlot::Failed,
                    };
                    self.engine.set_image(path, slot);
                    self.key.images += 1;
                    relayout = true;
                }
                Msg::Scaled(path, img) => {
                    self.images.accept_scaled(path, img, &valid);
                }
            }
        }
        // A just-loaded image changes the viewport. Wait for the new layout
        // before allocating another preview or scaling the placeholder size.
        if relayout {
            return true;
        }

        let mut missing = valid
            .keys()
            .filter(|p| !self.images.ready.contains_key(*p) && !self.engine.image_failed(p));
        if let Some(path) = missing.next()
            && let Some(dir) = self
                .path
                .as_deref()
                .and_then(Path::parent)
                .map(Path::to_owned)
        {
            let side = self.images.preview_side(missing.count() + 1);
            self.schedule_image(path.clone(), move |path| {
                let data = antheia_media::load(&dir, path, side).map(|d| {
                    let slot = ImageSlot::Ready {
                        width: d.width,
                        height: d.height,
                        density: 1,
                    };
                    (Img::new(d.rgba), slot)
                });
                Msg::Loaded(path.to_owned(), data)
            });
            return changed;
        }

        let free = SCALED_BYTES.saturating_sub(self.images.scaled_bytes());
        for (path, dims) in &valid {
            let Some(src) = self.images.ready.get(path) else {
                continue;
            };
            let (sw, sh) = (src.width, src.height);
            for &(w, h) in dims {
                if (w, h) == (sw, sh)
                    || w.max(h) > antheia_media::MAX_SIDE
                    || w as usize * h as usize * 4 > free
                    || self
                        .images
                        .scaled
                        .get(path)
                        .is_some_and(|sizes| sizes.contains_key(&(w, h)))
                {
                    continue;
                }
                let rgba = src.rgba.clone();
                self.schedule_image(path.clone(), move |path| {
                    let buf = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(sw, sh, &rgba)
                        .expect("decoded RGBA dimensions");
                    let out = image::imageops::resize(
                        &buf,
                        w,
                        h,
                        image::imageops::FilterType::CatmullRom,
                    );
                    Msg::Scaled(path.to_owned(), Img::new(out))
                });
                return changed;
            }
        }
        changed
    }

    fn current_image_sizes(&self, scale: f32) -> ImageSizes {
        let mut sizes = ImageSizes::new();
        let Some(laid) = self.engine.laid() else {
            return sizes;
        };
        let top = self.scroll_y - PAD_TOP;
        let (from, to) = (top - MARGIN, top + self.viewport_h + MARGIN);
        let mut items = Vec::new();
        for i in laid.block_at(from)..laid.blocks.len() {
            let y = laid.tops[i];
            if y > to {
                break;
            }
            let block = &laid.blocks[i].1;
            block.visible(from - y, to - y, &mut items);
            for &n in &items {
                let Item::Image { rect, path, .. } = &block.items[n as usize] else {
                    continue;
                };
                let width = (rect.w * scale).round().max(1.0) as u32;
                let height = (rect.h * scale).round().max(1.0) as u32;
                if sizes.len() >= MAX_VISIBLE && !sizes.contains_key(path) {
                    continue;
                }
                let group = sizes.entry(path.clone()).or_default();
                if group.len() < 8 {
                    group.insert((width, height));
                }
            }
        }
        sizes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use antheia_engine::typeset::{Faux, FontKind, Measure, Metrics};

    struct MeasureText;

    impl Measure for MeasureText {
        fn metrics(&self, _: FontKind, size: f32) -> Metrics {
            Metrics {
                ascent: size * 0.8,
                descent: size * 0.2,
                cell: size * 0.5,
                x_height: size * 0.5,
                cap_height: size * 0.7,
            }
        }

        fn measure_faux(&mut self, _: FontKind, _: Faux, size: f32, text: &str) -> f32 {
            text.chars().count() as f32 * size * 0.5
        }

        fn advance_faux(&mut self, _: FontKind, _: Faux, size: f32, _: char) -> f32 {
            size * 0.5
        }

        fn ink(&mut self, _: FontKind, _: Faux, _: f32, _: char) -> Option<(f32, f32)> {
            None
        }
    }

    fn img(width: u32, height: u32) -> Img {
        Img {
            width,
            height,
            rgba: Arc::new(vec![0; width as usize * height as usize * 4]),
        }
    }

    fn editor_with_images(text: &str) -> (DocEditor, PathBuf) {
        let doc = std::env::temp_dir().join("antheia-images.md");
        let path = doc.parent().unwrap().join("image.png");
        let mut editor = DocEditor::new(text, Some(doc));
        editor.set_readonly(true);
        editor.engine.set_image(
            path.clone(),
            ImageSlot::Ready {
                width: 100,
                height: 100,
                density: 1,
            },
        );
        editor.images.ready.insert(path.clone(), img(100, 100));
        relayout(&mut editor);
        (editor, path)
    }

    fn relayout(editor: &mut DocEditor) {
        let theme = editor.theme.clone();
        editor.engine.layout(editor.key, &theme, &mut MeasureText);
    }

    #[test]
    fn background_worker_loads_relative_image_and_updates_layout() {
        use std::time::{Duration, Instant};

        struct Fixture(PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(self.0.join("assets").join("本地 图.png"));
                let _ = std::fs::remove_dir(self.0.join("assets"));
                let _ = std::fs::remove_dir(&self.0);
            }
        }

        let dir = std::env::temp_dir().join(format!("qinote-preview-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        let root = Fixture(dir);
        let path = root.0.join("assets").join("本地 图.png");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        image::RgbaImage::new(48, 24).save(&path).unwrap();
        let mut editor = DocEditor::new(
            "![截图](assets/本地%20图.png)",
            Some(root.0.join("note.md")),
        );
        editor.set_readonly(true);
        editor.viewport_h = 360.0;
        relayout(&mut editor);
        assert!(editor.current_image_sizes(1.0).contains_key(&path));
        let deadline = Instant::now() + Duration::from_secs(10);
        while !editor.images.ready.contains_key(&path) {
            editor.pump_images(1.0);
            assert!(!editor.engine.image_failed(&path));
            assert!(Instant::now() < deadline, "后台解码超时");
            std::thread::sleep(Duration::from_millis(5));
        }
        relayout(&mut editor);
        assert_eq!(editor.engine.image_pixels(&path), Some((48, 24)));
        assert_eq!(editor.images.get(&path).unwrap().rgba.len(), 48 * 24 * 4);
    }

    #[test]
    fn cache_budget_includes_previews_and_rejects_oversize_resampling() {
        let mut store = ImageStore::default();
        let mut total = 0;
        for n in 0..MAX_VISIBLE {
            let side = store.preview_side(MAX_VISIBLE - n);
            assert!(side >= 96);
            total += side as usize * side as usize * 4;
            store
                .ready
                .insert(PathBuf::from(format!("{n}.png")), img(side, side));
        }
        assert!(total <= PREVIEW_BYTES);
        let path = PathBuf::from("0.png");
        let valid = [(path.clone(), [(1500, 1500)].into_iter().collect())]
            .into_iter()
            .collect();
        assert!(!store.accept_scaled(path, img(1500, 1500), &valid));
        assert_eq!(store.scaled_bytes(), 0);
    }

    #[test]
    fn viewport_expels_distant_pixels_but_keeps_layout_size() {
        let text = format!("![图](image.png)\n\n{}", "段落\n\n".repeat(200));
        let (mut editor, path) = editor_with_images(&text);
        editor.images.has_images = true;
        editor.viewport_h = 400.0;
        assert!(editor.current_image_sizes(1.0).contains_key(&path));
        editor.scroll_y = 2000.0;
        editor.pump_images(1.0);
        assert!(editor.images.ready.is_empty());
        assert_eq!(editor.engine.image_pixels(&path), Some((100, 100)));
    }

    #[test]
    fn borrowed_source_keeps_resampled_pixels_identical() {
        let source = image::RgbaImage::from_fn(11, 7, |x, y| {
            image::Rgba([(x * 19) as u8, (y * 31) as u8, 173, ((x + y) * 13) as u8])
        });
        let shared = Arc::new(source.as_raw().clone());
        let borrowed =
            image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(11, 7, shared.as_slice())
                .unwrap();
        assert_eq!(borrowed.as_raw().as_ptr(), shared.as_ptr());
        for (width, height) in [(5, 3), (18, 12)] {
            let expected = image::imageops::resize(
                &source,
                width,
                height,
                image::imageops::FilterType::CatmullRom,
            );
            let actual = image::imageops::resize(
                &borrowed,
                width,
                height,
                image::imageops::FilterType::CatmullRom,
            );
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn keeps_current_sizes_and_rejects_old_dimensions() {
        let path = PathBuf::from("image.png");
        let mut store = ImageStore::default();
        let valid = [(path.clone(), [(8, 8), (16, 16)].into_iter().collect())]
            .into_iter()
            .collect();

        assert!(store.accept_scaled(path.clone(), img(8, 8), &valid));
        assert!(store.accept_scaled(path.clone(), img(16, 16), &valid));
        assert_eq!(store.scaled.get(&path).unwrap().len(), 2);

        let current = [(path.clone(), [(24, 24)].into_iter().collect())]
            .into_iter()
            .collect();
        store.retain_scaled(&current);
        assert!(!store.accept_scaled(path.clone(), img(8, 8), &current));
        assert!(store.accept_scaled(path.clone(), img(24, 24), &current));
        assert_eq!(store.scaled.get(&path).unwrap().len(), 1);
        assert!(store.scaled.get(&path).unwrap().contains_key(&(24, 24)));
    }

    #[test]
    fn keeps_same_image_at_different_sizes_including_outside_viewport() {
        let text =
            "<img src=\"image.png\" width=\"8\">\n\ntext\n\n<img src=\"image.png\" width=\"16\">";
        let (mut editor, path) = editor_with_images(text);
        editor.viewport_h = 1.0;
        editor.images.done.lock().unwrap().extend([
            Msg::Scaled(path.clone(), img(16, 16)),
            Msg::Scaled(path.clone(), img(8, 8)),
        ]);

        assert!(editor.pump_images(1.0));

        let cached = editor.images.scaled.get(&path).unwrap();
        assert!(cached.contains_key(&(8, 8)));
        assert!(cached.contains_key(&(16, 16)));
        assert!(
            !editor.images.active,
            "completed sizes are not scheduled again"
        );
    }

    #[test]
    fn rejects_late_sizes_after_layout_and_dpi_changes() {
        let (mut editor, path) = editor_with_images("<img src=\"image.png\" width=\"50%\">");
        editor.key.width = 64.0;
        relayout(&mut editor);
        editor
            .images
            .done
            .lock()
            .unwrap()
            .push(Msg::Scaled(path.clone(), img(32, 32)));
        assert!(editor.pump_images(1.0));
        assert!(
            editor
                .images
                .scaled
                .get(&path)
                .unwrap()
                .contains_key(&(32, 32))
        );

        let generation = editor.engine.buffer().generation();
        editor.key.width = 48.0;
        relayout(&mut editor);
        editor.images.done.lock().unwrap().extend([
            Msg::Scaled(path.clone(), img(24, 24)),
            Msg::Scaled(path.clone(), img(32, 32)),
        ]);
        assert!(editor.pump_images(1.0));
        assert_eq!(editor.engine.buffer().generation(), generation);
        let cached = editor.images.scaled.get(&path).unwrap();
        assert_eq!(cached.len(), 1);
        assert!(cached.contains_key(&(24, 24)));

        editor.images.done.lock().unwrap().extend([
            Msg::Scaled(path.clone(), img(48, 48)),
            Msg::Scaled(path.clone(), img(24, 24)),
        ]);
        assert!(editor.pump_images(2.0));
        let cached = editor.images.scaled.get(&path).unwrap();
        assert_eq!(cached.len(), 1);
        assert!(cached.contains_key(&(48, 48)));
    }
}
