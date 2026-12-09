use std::io::Cursor;
use std::sync::{Arc, Condvar, Mutex, PoisonError};

use betteroffice_docx::{Document, Error, PngTarget, RenderOptions};
use zgx::task::LatestSender;

pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

pub enum Rendered {
    Page { page: usize, scale: f32, bitmap: Bitmap },
    End { pages: usize },
    Failed { page: usize, scale: f32, error: String },
}

pub type Job = (usize, f32);

#[derive(Default)]
struct Queue {
    jobs: Vec<Job>,
    busy: Option<Job>,
    done: Vec<Rendered>,
    closed: bool,
}

pub struct Renderer {
    shared: Arc<(Mutex<Queue>, Condvar)>,
}

impl Renderer {
    pub fn start(document: Document, wake: LatestSender<()>) -> Self {
        let shared: Arc<(Mutex<Queue>, Condvar)> = Arc::default();
        let worker = shared.clone();
        std::thread::spawn(move || {
            let (queue, ready) = &*worker;
            loop {
                let job = {
                    let mut q = queue.lock().unwrap_or_else(PoisonError::into_inner);
                    while q.jobs.is_empty() && !q.closed {
                        q = ready.wait(q).unwrap_or_else(PoisonError::into_inner);
                    }
                    if q.closed {
                        return;
                    }
                    let job = q.jobs.remove(0);
                    q.busy = Some(job);
                    job
                };
                let result = render(&document, job);
                let mut q = queue.lock().unwrap_or_else(PoisonError::into_inner);
                q.busy = None;
                q.done.push(result);
                drop(q);
                wake.send(());
            }
        });
        Self { shared }
    }

    pub fn want(&self, jobs: Vec<Job>) {
        let (queue, ready) = &*self.shared;
        let mut q = queue.lock().unwrap_or_else(PoisonError::into_inner);
        q.jobs = jobs.into_iter().filter(|job| Some(*job) != q.busy).collect();
        ready.notify_one();
    }

    pub fn take(&self) -> Vec<Rendered> {
        std::mem::take(&mut self.shared.0.lock().unwrap_or_else(PoisonError::into_inner).done)
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        let (queue, ready) = &*self.shared;
        queue.lock().unwrap_or_else(PoisonError::into_inner).closed = true;
        ready.notify_one();
    }
}

fn render(document: &Document, (page, scale): Job) -> Rendered {
    match document.render_png(PngTarget { page }, &RenderOptions { scale }) {
        Ok(rendered) => match decode(&rendered.bytes) {
            Ok(bitmap) => Rendered::Page { page, scale, bitmap },
            Err(error) => Rendered::Failed { page, scale, error },
        },
        Err(Error::Render(message)) if message == format!("page ordinal {page} is out of range") => Rendered::End { pages: page },
        Err(error) => Rendered::Failed { page, scale, error: error.to_string() },
    }
}

pub fn decode(png_bytes: &[u8]) -> Result<Bitmap, String> {
    let mut decoder = png::Decoder::new(Cursor::new(png_bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let mut buffer = vec![0; reader.output_buffer_size().ok_or("page image is too large")?];
    let info = reader.next_frame(&mut buffer).map_err(|e| e.to_string())?;
    buffer.truncate(info.buffer_size());
    let pixels = match info.color_type {
        png::ColorType::Rgba => buffer,
        png::ColorType::Rgb => buffer.chunks_exact(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        other => return Err(format!("unexpected page image format {other:?}")),
    };
    Ok(Bitmap { width: info.width, height: info.height, pixels })
}
