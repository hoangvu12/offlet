use std::collections::HashSet;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use docx_layout::display_list::{DisplayPage, Primitive};
use ooxml_text::{FontId, GlyphOutline};

use super::engine::formatting::{Marks, StyleList};
use super::engine::{Change, Changes, Engine, Selection};
use super::paint::GlyphKey;

const PAUSE: Duration = Duration::from_millis(600);

pub struct Update {
    pub layout: Changes,
    pub outlines: Vec<(GlyphKey, GlyphOutline)>,
    pub depth: usize,
    pub change: Option<Change>,
    pub selection: Option<Selection>,
    pub pending: Option<Marks>,
    pub styles: StyleList,
    pub done: u64,
}

type Job = Box<dyn FnOnce(&mut Engine) -> Result<(), String> + Send>;
type Wake = Arc<Mutex<Option<Box<dyn Fn() + Send>>>>;

pub struct Host {
    jobs: Sender<Job>,
    updates: Receiver<Result<Update, String>>,
    wake: Wake,
}

impl Host {
    pub fn open(bytes: Vec<u8>) -> Result<(Self, Update), String> {
        let (jobs, inbox) = channel::<Job>();
        let (outbox, updates) = channel();
        let wake: Wake = Arc::default();
        let waker = wake.clone();
        let send = move |update: Result<Update, String>| {
            let sent = outbox.send(update).is_ok();
            if let Some(wake) = waker.lock().unwrap_or_else(PoisonError::into_inner).as_ref() {
                wake();
            }
            sent
        };
        std::thread::Builder::new()
            .name("docx-engine".to_owned())
            .spawn(move || {
                let mut engine = match Engine::open(&bytes) {
                    Ok(engine) => engine,
                    Err(error) => {
                        send(Err(error));
                        return;
                    }
                };
                drop(bytes);
                let mut sent = HashSet::new();
                let mut done = 0;
                if !send(Ok(update(&mut engine, &mut sent, done))) {
                    return;
                }
                let rest = match engine.build_rest() {
                    Ok(true) => Some(Ok(update(&mut engine, &mut sent, done))),
                    Ok(false) => None,
                    Err(error) => Some(Err(error)),
                };
                if rest.is_some_and(|rest| !send(rest)) {
                    return;
                }
                engine.prepare();
                loop {
                    let building = !engine.has_pending() && engine.has_unbuilt();
                    let mut results = match inbox.recv_timeout(if building { Duration::ZERO } else { PAUSE }) {
                        Ok(job) => {
                            done += 1;
                            vec![job(&mut engine)]
                        }
                        Err(RecvTimeoutError::Timeout) if building || engine.has_pending() => vec![engine.settle()],
                        Err(RecvTimeoutError::Timeout) => continue,
                        Err(RecvTimeoutError::Disconnected) => return,
                    };
                    while let Ok(job) = inbox.try_recv() {
                        done += 1;
                        results.push(job(&mut engine));
                    }
                    let failed = results.into_iter().filter_map(Result::err).any(|error| !send(Err(error)));
                    if failed || !send(Ok(update(&mut engine, &mut sent, done))) {
                        return;
                    }
                    engine.prepare();
                }
            })
            .map_err(|e| e.to_string())?;
        let first = updates.recv().map_err(|_| "the Word engine stopped".to_owned())??;
        Ok((Self { jobs, updates, wake }, first))
    }

    pub fn on_update(&self, wake: impl Fn() + Send + 'static) {
        wake();
        *self.wake.lock().unwrap_or_else(PoisonError::into_inner) = Some(Box::new(wake));
    }

    pub fn try_next(&self) -> Option<Result<Update, String>> {
        self.updates.try_recv().ok()
    }

    pub fn run(&self, job: impl FnOnce(&mut Engine) -> Result<(), String> + Send + 'static) {
        let _ = self.jobs.send(Box::new(job));
    }
}

fn update(engine: &mut Engine, sent: &mut HashSet<GlyphKey>, done: u64) -> Update {
    let layout = engine.changes();
    let mut fresh: Vec<GlyphKey> = layout.pages().into_iter().flat_map(glyph_keys).filter(|key| sent.insert(*key)).collect();
    fresh.sort_unstable();
    let outlines = docx_layout::with_measure_fonts_ref(|store| {
        fresh
            .into_iter()
            .filter_map(|key @ (font, glyph)| Some((key, store.outline_glyph(FontId::from_u32(font), u16::try_from(glyph).ok()?).ok()?)))
            .collect()
    });
    Update {
        layout,
        outlines,
        depth: engine.depth(),
        change: engine.take_change(),
        selection: engine.selection().cloned(),
        pending: engine.pending().cloned(),
        styles: engine.styles(),
        done,
    }
}

fn glyph_keys(page: &DisplayPage) -> impl Iterator<Item = GlyphKey> + '_ {
    let regions = [&page.header, &page.footer].into_iter().flatten().map(|region| &region.primitives[..]);
    let notes = page.note_areas.iter().flat_map(|area| [&area.separator_primitives[..], &area.primitives[..]]);
    std::iter::once(&page.primitives[..]).chain(regions).chain(notes).flatten().flat_map(|primitive| match primitive {
        Primitive::GlyphRun(run) => run.glyphs.iter().map(|glyph| (run.font_id, glyph.id)).collect(),
        _ => Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::mpsc::channel;
    use std::time::{Duration, Instant};

    use docx_edit::Loc;
    use docx_layout::display_list::{DisplayPage, Primitive};

    use super::{Host, Job, Update, glyph_keys};
    use crate::docx::engine::{Engine, Layout};
    use crate::docx::paint::GlyphKey;
    use crate::docx::sample;

    fn next(host: &Host) -> Update {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            if let Some(update) = host.try_next() {
                return update.unwrap();
            }
            assert!(Instant::now() < deadline, "no update from the engine thread");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn text(layout: &Layout) -> String {
        layout
            .pages()
            .iter()
            .flat_map(|page| &page.primitives)
            .filter_map(|primitive| match primitive {
                Primitive::GlyphRun(run) if run.attrs.doc_start.is_some() => Some(run.text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn absorb(layout: &mut Layout, update: Update, known: &mut HashSet<GlyphKey>) -> bool {
        known.extend(update.outlines.iter().map(|(key, _)| *key));
        layout.apply_returning_changed_pages(update.layout);
        layout.pages().iter().flat_map(glyph_keys).all(|key| known.contains(&key))
    }

    fn six_pages() -> Vec<u8> {
        let body: String = (0..6)
            .map(|page| {
                let break_before = if page > 0 { "<w:pPr><w:pageBreakBefore/></w:pPr>" } else { "" };
                format!(r#"<w:p w14:paraId="{:08X}">{break_before}<w:r><w:t>Page {page} text</w:t></w:r></w:p>"#, 0x1000_0001 + page)
            })
            .collect();
        sample::docx(&body)
    }

    fn at(offset: u32) -> Loc {
        Loc { story: "body".to_owned(), para: "10000001".to_owned(), offset }
    }

    #[test]
    fn pages_and_edits_arrive_from_the_engine_thread_with_their_glyph_outlines() {
        let (host, first) = Host::open(six_pages()).unwrap();
        let (mut layout, mut known) = (Layout::default(), HashSet::new());

        assert!(absorb(&mut layout, first, &mut known));
        assert_eq!(layout.pages().len(), 6);
        assert!(text(&layout).starts_with("Page 0 textPage 1 textPage 2 text"));

        assert!(absorb(&mut layout, next(&host), &mut known));
        assert_eq!(text(&layout), (0..6).map(|page| format!("Page {page} text")).collect::<String>());

        host.run(|engine| {
            engine.insert(&at(4), "Zq")?;
            engine.flush()
        });
        assert!(absorb(&mut layout, next(&host), &mut known));
        assert!(text(&layout).starts_with("PageZq 0 text"), "{}", text(&layout));
    }

    fn catch_up(host: &Host, layout: &mut Layout, done: u64) -> usize {
        loop {
            let update = next(host);
            let (sent, reached) = (update.layout.pages().len(), update.done >= done);
            layout.apply_returning_changed_pages(update.layout);
            if reached {
                return sent;
            }
        }
    }

    #[test]
    fn an_edit_sends_only_its_page_and_the_copy_stays_equal_to_the_engine_layout() {
        let (host, first) = Host::open(six_pages()).unwrap();
        let mut layout = Layout::default();
        layout.apply_returning_changed_pages(first.layout);
        layout.apply_returning_changed_pages(next(&host).layout);
        let steps: [(&str, Job); 4] = [
            ("typing", Box::new(|engine| engine.insert(&at(4), "Zq"))),
            ("Enter", Box::new(|engine| {
                engine.select(at(2), at(2));
                engine.enter()
            })),
            ("Backspace", Box::new(|engine| engine.backspace(false))),
            ("a full layout", Box::new(Engine::flush)),
        ];

        for (done, (step, job)) in (1..).step_by(2).zip(steps) {
            host.run(job);
            let sent = catch_up(&host, &mut layout, done);
            if step == "typing" {
                assert_eq!(sent, 1, "typing on page 1 sent more than its page");
            }
            let (sender, receiver) = channel();
            host.run(move |engine| {
                sender.send(engine.layout().pages().to_vec()).unwrap();
                Ok(())
            });
            let engine_pages: Vec<DisplayPage> = receiver.recv().unwrap();
            catch_up(&host, &mut layout, done + 1);
            assert!(layout.pages() == engine_pages, "the copy differs from the engine after {step}");
        }
        assert!(text(&layout).starts_with("PageZq 0 textPage 1 text"), "{}", text(&layout));
    }
}
