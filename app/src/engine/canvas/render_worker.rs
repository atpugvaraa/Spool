//! Canvas rendering off the UI thread. The latest request wins (queued older ones are
//! skipped); the UI shows each finished image, re-projected to the current view, until the
//! next one arrives.
//! The renderer keeps its last image ([`figcraft_render::Retained`]): a pan renders only the
//! uncovered strips and an edit only the areas of the layers that changed.
//! A new zoom can't reuse that image, and the old one, re-projected, covers little of the view
//! after a zoom out (an eighth of the width from 800% to 100%). When full renders are slow, the
//! whole view is first rendered coarsely ([`PREVIEW_FACTOR`] times fewer pixels each way, kept
//! apart from the full image so pans and edits still build on it), then refined unless a newer
//! request is already waiting.
//! Without a measure of the new render (the first one, another page or file, a zoom after quick
//! renders) nothing is spent up front: a watchdog thread renders the preview once the render
//! from scratch has run past [`PREVIEW_AFTER_MS`], beside it (the full render keeps the other
//! cores), and drops it if the full image is there first.
//! A third thread keeps a coarse image of the area around the view ([`Surround`]): where the
//! canvas image doesn't reach (a pan past its edge before the strips are drawn, a zoom out) the
//! canvas shows that, blurred, instead of the bare page colour.
//!
//! This is a port of figcraft's egui render worker onto GPUI. egui's context became a wake
//! hook ([`Worker::new`]) because GPUI contexts belong to the UI thread, and an image is a
//! [`gpui::RenderImage`] converted by [`crate::canvas_render`]. GPUI's atlas has no path for
//! patching bytes into a live texture, so [`Pixels::Patches`] hands each changed part over as
//! an image of its own at its position; a canvas can draw them over the held image. The
//! browser worker (`Inline`) is not ported: Spool has no wasm build.

#![expect(dead_code)]

use std::sync::Arc;
use std::time::Instant;

use figcraft_doc::color::ColorProfile;
use figcraft_doc::{Document, NodeId};
use figcraft_render::{Begun, Pixmap, Retained, Steps, View, Work};
use gpui::RenderImage;

use crate::canvas_render::to_render_image;

/// A preview has this many times fewer pixels each way than the view it stands in for.
pub const PREVIEW_FACTOR: f64 = 4.0;
/// Full renders quicker than this (about a frame) show without a preview.
pub const PREVIEW_AFTER_MS: f64 = 12.0;
/// A zoom's preview is refined only once no newer request came for this long (or for as long as
/// the last full render took, when shorter): a full render can't be stopped, so one between every
/// two wheel steps of a zoom held it up.
pub const SETTLE_MS: u64 = 120;
/// A full render is drawn a band at a time ([`figcraft_render::Steps`]): at least one band a
/// frame, and more while they fit in this long, so input is handled while it draws. A band of a
/// render that takes seconds takes a fraction of that (see [`MAX_BANDS`]).
pub const STEP_MS: f64 = 24.0;
/// Bands are at least this many rows ...
const MIN_BAND_ROWS: u32 = 64;
/// ... and a view has at most this many: a frame draws at least one band, so the longest frame of
/// a render drawn in steps is about a band's time, a part of the render rather than the whole of
/// it.
const MAX_BANDS: u32 = 8;

#[derive(Clone)]
pub struct Job {
    pub doc: Arc<Document>,
    pub page: NodeId,
    pub view: View,
    pub outline: bool,
    /// Outline mode's options (hidden layers, object bounds).
    pub outline_extras: figcraft_render::Outline,
    /// Layers drawn as outlines (outlines for the selection).
    pub outlined: Vec<NodeId>,
    pub skip: Vec<NodeId>,
    /// Only this layer (the focus view).
    pub solo: Option<NodeId>,
    /// Soft-proof sRGB: stripe the colours sRGB can't show.
    pub proof: bool,
    /// A board's dot grid under the layers.
    pub dots: Option<figcraft_render::Dots>,
    /// The interface is dark: sections draw in dark tones.
    pub dark_sections: bool,
    /// The document's identity: images of other files are never shown.
    pub uid: u64,
    /// A transient render belongs to this highlighter gesture, never to the page's stable image.
    pub highlighter_generation: Option<u64>,
    /// What code shaders read.
    pub live: figcraft_render::Live,
    /// A coarse preview may come first when the zoom changes (not in pixel preview, whose pixels
    /// are the point).
    pub zoom_preview: bool,
    /// When the UI asked for it: how long the image took to reach the screen.
    pub at: Instant,
}

/// What a finished render hands the canvas for its texture.
pub enum Pixels {
    /// The whole image.
    Whole(Arc<RenderImage>),
    /// The parts that differ from the image the canvas said its texture holds
    /// ([`Worker::texture_holds`]): each goes at its position (x, y). An edit redraws a part of
    /// the view; converting and uploading all of it again cost more than drawing the part.
    /// GPUI's atlas has no patch path, so these are drawn over the held image rather than
    /// uploaded into it.
    Patches(Vec<([usize; 2], Arc<RenderImage>)>),
}

impl Pixels {
    /// The whole image, when that is what this is.
    pub fn whole(&self) -> Option<&Arc<RenderImage>> {
        match self {
            Pixels::Whole(image) => Some(image),
            Pixels::Patches(_) => None,
        }
    }
}

pub struct Done {
    /// The image, ready for a texture (converted off the UI thread).
    pub image: Pixels,
    /// Which image of the worker's this is, numbered as they are drawn (0: a preview, or a
    /// worker that doesn't number them): what the canvas reports back as its texture's.
    pub frame: u64,
    /// The view the image shows (the requested one snapped outwards to whole device pixels).
    pub view: View,
    pub ms: f64,
    pub work: Work,
    /// What it is an image of ([`Job::uid`], [`Job::page`]).
    pub uid: u64,
    pub page: NodeId,
    pub highlighter_generation: Option<u64>,
    /// A coarse preview, refined by a later image unless a newer request replaced it.
    pub coarse: bool,
    /// The image leaves out the layers of [`Job::skip`] (a drag's base render): not the page's
    /// complete image.
    pub skipped: bool,
    /// [`Job::at`].
    pub at: Instant,
    /// The request it answers, numbered by the worker in order (0 outside a worker).
    pub seq: u64,
}

/// A render of a document in `profile` as an image for the screen (sRGB).
pub fn screen_image(pix: &Pixmap, profile: ColorProfile) -> Option<Arc<RenderImage>> {
    screen_pixels(pix, profile)
}

/// [`screen_image`] of `pix`'s premultiplied RGBA pixels.
fn screen_pixels(pix: &Pixmap, profile: ColorProfile) -> Option<Arc<RenderImage>> {
    if profile.is_srgb() {
        return to_render_image(pix);
    }
    let mut data = pix.data().to_vec();
    profile
        .conversion_to(ColorProfile::Srgb)
        .apply_pixels(&mut data);
    let mut converted = Pixmap::new(pix.width(), pix.height())?;
    converted.data_mut().copy_from_slice(&data);
    to_render_image(&converted)
}

/// `pix` in sRGB, for a soft proof that marks it after the fact.
fn screen_pixmap(pix: &Pixmap, profile: ColorProfile) -> Option<Pixmap> {
    if profile.is_srgb() {
        let mut copy = Pixmap::new(pix.width(), pix.height())?;
        copy.data_mut().copy_from_slice(pix.data());
        return Some(copy);
    }
    let mut data = pix.data().to_vec();
    profile
        .conversion_to(ColorProfile::Srgb)
        .apply_pixels(&mut data);
    let mut converted = Pixmap::new(pix.width(), pix.height())?;
    converted.data_mut().copy_from_slice(&data);
    Some(converted)
}

/// The areas `[x, y, width, height]` of `pix` as images at their positions; `None` when one
/// doesn't lie in it.
fn screen_patches(
    pix: &Pixmap,
    areas: &[[u32; 4]],
    profile: ColorProfile,
) -> Option<Vec<([usize; 2], Arc<RenderImage>)>> {
    let row = pix.width() as usize * 4;
    areas
        .iter()
        .map(|&[x, y, w, h]| {
            let (x, y, w, h) = (x as usize, y as usize, w as usize, h as usize);
            if w == 0 || h == 0 || x + w > pix.width() as usize || y + h > pix.height() as usize {
                return None;
            }
            let mut rgba = Vec::with_capacity(w * h * 4);
            for r in y..y + h {
                rgba.extend_from_slice(pix.data().get(r * row + x * 4..r * row + (x + w) * 4)?);
            }
            let mut patch = Pixmap::new(w as u32, h as u32)?;
            patch.data_mut().copy_from_slice(&rgba);
            Some(([x, y], screen_pixels(&patch, profile)?))
        })
        .collect()
}

/// Soft proof: grey diagonal stripes over the pixels whose colours sRGB can't show.
fn mark_outside_srgb(image: &mut Pixmap, source: &Pixmap, profile: ColorProfile) {
    let w = image.width().max(1) as usize;
    let clipped = profile
        .conversion_to(ColorProfile::Srgb)
        .clipped_pixels(source.data());
    for (i, px) in image.data_mut().chunks_exact_mut(4).enumerate() {
        if clipped.get(i).copied().unwrap_or(false) && ((i % w) + (i / w)) % 8 < 4 {
            px.copy_from_slice(&[128, 128, 128, 255]);
        }
    }
}

/// The canvas is a preview: what's too small to see in detail at this zoom is approximated.
fn options(job: &Job) -> figcraft_render::Options {
    figcraft_render::Options {
        outline_mode: job.outline,
        outline: job.outline_extras,
        outlined: job.outlined.clone(),
        skip: job.skip.clone(),
        solo: job.solo,
        lod: true,
        magnified_image_pixels: true,
        dots: job.dots,
        dark_sections: job.dark_sections,
        live: job.live,
        ..Default::default()
    }
}

/// Render `view` of the job (its own view, or the coarse one standing in for it).
fn run(job: &Job, view: &View, retained: &mut Retained, coarse: bool) -> Option<Done> {
    let t0 = Instant::now();
    let (view, pix, work) = retained.render(&job.doc, job.page, view, &options(job))?;
    done(
        job,
        view,
        pix,
        work,
        t0.elapsed().as_secs_f64() * 1000.0,
        coarse,
        None,
    )
}

/// The image `pix` of `view`, rendered for `job` in `ms`. With `patched`, only those areas of it
/// (see [`Pixels::Patches`]): the caller knows the canvas holds the rest. A soft proof stripes
/// the whole image, and a highlighter preview has a texture of its own, so both are always
/// handed over whole.
fn done(
    job: &Job,
    view: View,
    pix: &Pixmap,
    work: Work,
    ms: f64,
    coarse: bool,
    patched: Option<&[[u32; 4]]>,
) -> Option<Done> {
    let patches = patched
        .filter(|_| !job.proof && job.highlighter_generation.is_none())
        .and_then(|areas| screen_patches(pix, areas, job.doc.color_profile));
    let image = match patches {
        Some(parts) => Pixels::Patches(parts),
        None => {
            if job.proof {
                let mut screen = screen_pixmap(pix, job.doc.color_profile)?;
                mark_outside_srgb(&mut screen, pix, job.doc.color_profile);
                Pixels::Whole(to_render_image(&screen)?)
            } else {
                Pixels::Whole(screen_image(pix, job.doc.color_profile)?)
            }
        }
    };
    Some(Done {
        image,
        frame: 0,
        view,
        ms,
        work,
        uid: job.uid,
        page: job.page,
        highlighter_generation: job.highlighter_generation,
        coarse,
        skipped: !job.skip.is_empty(),
        at: job.at,
        seq: 0,
    })
}

/// The coarse image around the view is this many views wide and tall, centred on it.
const SURROUND_SPAN: f64 = 3.0;

/// The area [`SURROUND_SPAN`] times as wide and tall as `view`, centred on it, with
/// [`PREVIEW_FACTOR`] times fewer pixels per page unit (`view` is at most as large as a texture,
/// so this is too).
pub fn surround_view(view: &View) -> View {
    let c = coarse_view(view);
    let s = c.scale.max(1e-9);
    let (w, h) = (f64::from(c.width), f64::from(c.height));
    let pad = (SURROUND_SPAN - 1.0) / 2.0;
    let side = |n: f64| (n * SURROUND_SPAN).ceil().max(1.0) as u32;
    View {
        origin: (view.origin.0 - pad * w / s, view.origin.1 - pad * h / s),
        scale: c.scale,
        width: side(w),
        height: side(h),
    }
}

/// Whether `around` reaches a third of `view`'s size past each of its sides: a pan that far
/// shows no edge.
fn reaches(around: &View, view: &View) -> bool {
    let (a, v) = (around.page_rect(), view.page_rect());
    let (mx, my) = (v.width() / 3.0, v.height() / 3.0);
    a.x0 <= v.x0 - mx && a.y0 <= v.y0 - my && a.x1 >= v.x1 + mx && a.y1 >= v.y1 + my
}

/// Whether `a` and `b` are the same view, bit for bit.
fn same_view(a: &View, b: &View) -> bool {
    (
        a.origin.0.to_bits(),
        a.origin.1.to_bits(),
        a.scale.to_bits(),
        a.width,
        a.height,
    ) == (
        b.origin.0.to_bits(),
        b.origin.1.to_bits(),
        b.scale.to_bits(),
        b.width,
        b.height,
    )
}

/// The coarse image of the area around the view ([`surround_view`]), kept between requests.
#[derive(Default)]
pub struct Surround {
    retained: Retained,
    /// The file, page and view of the image handed over last, and whether it was soft-proofed
    /// (marked after the render, so the kept image can't tell).
    of: Option<(u64, NodeId, View, bool)>,
}

impl Surround {
    /// The image around `job`'s view when the one handed over last no longer stands for it (of
    /// another file, page or zoom, short of a third of a view past an edge, or the document
    /// changed), drawn on the kept one: a pan shifts it and redraws the strips, an edit the
    /// areas that changed. `None` in pixel preview, whose pixels are the point.
    pub fn render(&mut self, job: &Job) -> Option<Done> {
        if !job.zoom_preview {
            return None;
        }
        let want = surround_view(&job.view);
        let view = match &self.of {
            Some((uid, page, have, _))
                if *uid == job.uid
                    && *page == job.page
                    && have.scale.to_bits() == want.scale.to_bits()
                    && reaches(have, &job.view) =>
            {
                have.clone()
            }
            _ => want,
        };
        let same = self.of.as_ref().is_some_and(|(uid, page, have, proof)| {
            *uid == job.uid && *page == job.page && *proof == job.proof && same_view(have, &view)
        });
        let t0 = Instant::now();
        let d = guarded(&mut self.retained, |r| {
            let (snapped, pix, work) = r.render(&job.doc, job.page, &view, &options(job))?;
            if same && work == Work::Reused {
                return None;
            }
            done(
                job,
                snapped,
                pix,
                work,
                t0.elapsed().as_secs_f64() * 1000.0,
                true,
                None,
            )
        });
        if d.is_some() {
            self.of = Some((job.uid, job.page, view, job.proof));
        }
        d
    }
}

/// `view` with [`PREVIEW_FACTOR`] times fewer pixels each way, showing at least the same area.
pub fn coarse_view(view: &View) -> View {
    let shrink = |n: u32| (f64::from(n) / PREVIEW_FACTOR).ceil().max(1.0) as u32;
    View {
        origin: view.origin,
        scale: view.scale / PREVIEW_FACTOR,
        width: shrink(view.width),
        height: shrink(view.height),
    }
}

/// What the render thread keeps between jobs: the canvas image, the previews standing in for it
/// while the zoom changes, and what the last full render drew and took.
pub struct Renders {
    full: Retained,
    preview: Retained,
    /// The last full render's document, page and scale.
    last: Option<(u64, NodeId, f64)>,
    last_shown: Option<(u64, NodeId, View)>,
    /// How long the last render from scratch took.
    full_ms: f64,
    /// Previews come first only when renders from scratch take at least this long.
    preview_after_ms: f64,
    /// A full render being drawn band by band: the job it was started for, the font generation
    /// then, the bands and the time they took so far.
    steps: Option<Stepping>,
    /// The number of the image `full` keeps: every image drawn there gets the next one
    /// ([`Done::frame`]), handed to the canvas or not.
    frame: u64,
    /// Whether that image was handed over with a soft proof's stripes ([`Job::proof`]).
    frame_proofed: bool,
    #[cfg(test)]
    refine_gate: Option<RefineGate>,
}

#[cfg(test)]
pub(crate) type RefineGate = Arc<dyn Fn(&Job, Option<Done>) -> Option<Done> + Send + Sync>;

/// A full render drawn in steps and what it is of: a newer job of the same file, page, zoom, size
/// and render options keeps it going (its image is then patched to the job, as a pan or an edit
/// is), any other drops it.
struct Stepping {
    job: Job,
    fonts: u64,
    steps: Box<Steps>,
    spent: f64,
}

/// Whether `a` and `b` are drawn the same way: the same file, page, zoom, size and options (the
/// view may be elsewhere and the document edited: a render of one is patched to the other).
fn same_settings(a: &Job, b: &Job) -> bool {
    a.uid == b.uid
        && a.page == b.page
        && a.highlighter_generation == b.highlighter_generation
        && a.view.scale.to_bits() == b.view.scale.to_bits()
        && (a.view.width, a.view.height) == (b.view.width, b.view.height)
        && a.outline == b.outline
        && a.outline_extras == b.outline_extras
        && a.outlined == b.outlined
        && a.skip == b.skip
        && a.solo == b.solo
        && a.proof == b.proof
        && a.dots == b.dots
}

/// Whether a render drawn for `a` (with fonts of generation `fonts`) is `b`'s image as it is:
/// the same settings, document and view, and no fonts arrived meanwhile.
fn same_request(a: &Job, fonts: u64, b: &Job) -> bool {
    same_settings(a, b)
        && Arc::ptr_eq(&a.doc, &b.doc)
        && a.view.origin.0.to_bits() == b.view.origin.0.to_bits()
        && a.view.origin.1.to_bits() == b.view.origin.1.to_bits()
        && figcraft_text::layout_generation() == fonts
}

/// What [`Renders::refine_for`] got to.
pub enum Refined {
    /// The image (`None`: nothing could be drawn).
    Done(Option<Done>),
    /// Bands remain: call again (next frame).
    More,
    /// A full render drawn for what has changed since (an edit, a pan or images that came while
    /// it was drawn), shown meanwhile; it is drawn again: call again.
    Shown(Done),
}

impl Default for Renders {
    fn default() -> Self {
        Self::with_threshold(PREVIEW_AFTER_MS)
    }
}

impl Renders {
    /// Previews when renders from scratch take at least `ms` (tests: 0, always).
    pub fn with_threshold(ms: f64) -> Self {
        Self {
            full: Retained::default(),
            preview: Retained::default(),
            last: None,
            last_shown: None,
            full_ms: 0.0,
            preview_after_ms: ms,
            steps: None,
            frame: 0,
            frame_proofed: false,
            #[cfg(test)]
            refine_gate: None,
        }
    }

    #[cfg(test)]
    pub(crate) fn with_refine_gate(self, gate: RefineGate) -> Self {
        Self {
            refine_gate: Some(gate),
            ..self
        }
    }

    fn keep(&mut self, job: &Job, d: &Done) {
        self.last = Some((job.uid, job.page, job.view.scale));
        self.handed_over(d);
    }

    fn handed_over(&mut self, d: &Done) {
        self.late_preview_stayed(d.uid, d.page, d.view.clone());
    }

    pub fn late_preview_stayed(&mut self, uid: u64, page: NodeId, view: View) {
        self.last_shown = Some((uid, page, view));
    }

    fn kept_image_is_as_sharp_as_a_preview(&self, job: &Job) -> bool {
        let Some((uid, page, kept)) = &self.last_shown else {
            return false;
        };
        let (outer, inner) = (kept.page_rect(), job.view.page_rect());
        *uid == job.uid
            && *page == job.page
            && job.view.scale >= kept.scale
            && job.view.scale <= kept.scale * PREVIEW_FACTOR
            && outer.x0 <= inner.x0
            && outer.y0 <= inner.y0
            && outer.x1 >= inner.x1
            && outer.y1 >= inner.y1
    }

    /// Whether `job` is a render from scratch: the kept image is of another zoom, page or file, or
    /// there is none.
    fn starts_over(&self, job: &Job) -> bool {
        self.last.is_none_or(|(uid, page, scale)| {
            uid != job.uid || page != job.page || scale.to_bits() != job.view.scale.to_bits()
        })
    }

    /// Whether `job` gets a preview first: it renders from scratch and those have been slow on a
    /// page already drawn (the first render has no measure).
    fn wants_preview(&self, job: &Job) -> bool {
        job.zoom_preview
            && self.last.is_some()
            && self.full_ms_so_far() >= self.preview_after_ms
            && self.starts_over(job)
            && !self.kept_image_is_as_sharp_as_a_preview(job)
    }

    /// How long the last render from scratch took, or what the one being drawn in steps has taken
    /// so far when that is more: a render dropped mid-way (a zoom going on) leaves a measure too.
    pub fn full_ms_so_far(&self) -> f64 {
        self.full_ms
            .max(self.steps.as_ref().map_or(0.0, |s| s.spent))
    }

    /// Whether `job` should get a preview should its render run long: from scratch, with none first.
    pub fn wants_late_preview(&self, job: &Job) -> bool {
        job.zoom_preview
            && self.starts_over(job)
            && !self.wants_preview(job)
            && !self.kept_image_is_as_sharp_as_a_preview(job)
    }

    /// The coarse preview of the whole of `job`'s view, when one should come first.
    pub fn preview(&mut self, job: &Job) -> Option<Done> {
        if !self.wants_preview(job) {
            return None;
        }
        let done = preview_with(job, &mut self.preview);
        if let Some(d) = &done {
            self.handed_over(d);
        }
        done
    }

    /// `d`, an image drawn in `full` just now for a job with soft proof `proofed`, numbered.
    fn numbered(&mut self, d: Done, proofed: bool) -> Done {
        self.frame += 1;
        self.frame_proofed = proofed;
        Done {
            frame: self.frame,
            ..d
        }
    }

    /// The image of `job`'s view, built on the kept one where it can be.
    pub fn refine(&mut self, job: &Job) -> Option<Done> {
        let done = guarded(&mut self.full, |r| run(job, &job.view, r, false));
        #[cfg(test)]
        let done = match &self.refine_gate {
            Some(gate) => gate(job, done),
            None => done,
        };
        let done = done.map(|d| self.numbered(d, job.proof));
        if let Some(d) = &done {
            self.keep(job, d);
            if d.work == Work::Full {
                self.full_ms = d.ms;
            }
        }
        done
    }

    /// [`Self::refine`] for about `budget_ms` at a time: a full render is drawn band by
    /// band over several calls, the kept image (re-projected) or the preview showing meanwhile.
    ///
    /// `holds` is the number of the image the canvas's texture holds ([`Done::frame`]), if it is
    /// one of these: a render that only patches that image hands over the patches.
    pub fn refine_for(&mut self, job: &Job, budget_ms: f64, holds: Option<u64>) -> Refined {
        let t0 = Instant::now();
        if let Some(s) = self.steps.as_ref() {
            if !same_settings(&s.job, job) {
                // Dropped for a render of the new view. What its bands took is at least what a
                // full render takes: enough for the next zoom to get its preview and its wait.
                self.full_ms = self.full_ms.max(s.spent);
                self.steps = None;
            }
        }
        if self.steps.is_none() {
            if let Some(r) = self.begin(job, t0, None, holds) {
                return r;
            }
        }
        let Some(s) = self.steps.as_mut() else {
            return Refined::Done(None);
        };
        let steps = &mut s.steps;
        let stepped = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| loop {
            if steps.step() {
                return true;
            }
            if t0.elapsed().as_secs_f64() * 1000.0 >= budget_ms {
                return false;
            }
        }));
        s.spent += t0.elapsed().as_secs_f64() * 1000.0;
        match stepped {
            Ok(false) => Refined::More,
            Ok(true) => {
                let Some(Stepping {
                    job: drawn_for,
                    fonts,
                    steps,
                    spent,
                }) = self.steps.take()
                else {
                    return Refined::Done(None);
                };
                let (view, pix) = self.full.finish(*steps);
                self.full_ms = spent;
                // The image of the job it was started for: its document's colour profile, its
                // proof setting and its request time.
                let drawn = done(&drawn_for, view, pix, Work::Full, spent, false, None);
                let drawn = drawn.map(|d| self.numbered(d, drawn_for.proof));
                // Drawn for this very request: shown, done. Otherwise kept, then started on like
                // any render: an edit, a pan or images that came meanwhile are patched in, or it
                // is drawn again in steps (never all at once here), this one shown till then.
                if same_request(&drawn_for, fonts, job) {
                    return Refined::Done(self.finished(job, drawn));
                }
                self.begin(job, t0, drawn, holds).unwrap_or(Refined::More)
            }
            Err(_) => {
                self.steps = None;
                self.full.clear();
                Refined::Done(None)
            }
        }
    }

    /// Start `job` on the kept image: done when it is reused or patched, `None` when a full render
    /// is now drawn in steps. `drawn` is the kept image just drawn in steps: what a reuse shows,
    /// else shown while it is drawn again.
    fn begin(
        &mut self,
        job: &Job,
        t0: Instant,
        mut drawn: Option<Done>,
        holds: Option<u64>,
    ) -> Option<Refined> {
        // The snapped view may be a row taller.
        let rows = job
            .view
            .height
            .saturating_add(1)
            .div_ceil(MAX_BANDS)
            .max(MIN_BAND_ROWS);
        // The canvas holds the image this render starts from: one that only patches it hands
        // over the patches.
        // Not when that image was handed over with a soft proof's stripes on it: the renderer's
        // image has none, so patches of it (none at all, when only the proof was turned off)
        // would leave them on the texture.
        let held = holds.is_some_and(|f| f == self.frame) && !self.frame_proofed;
        let full = &mut self.full;
        let begun = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let (view, work) = match full.begin(&job.doc, job.page, &job.view, &options(job), rows)
            {
                Some(Begun::Done(view, _, work)) => (view, work),
                Some(Begun::Steps(steps)) => return Ok(steps),
                None => return Err(Box::new(None)),
            };
            Err(Box::new(match drawn.take() {
                Some(d) if work == Work::Reused => Some((d, false)),
                _ => full.image().and_then(|pix| {
                    let patched = full.patched().filter(|_| held);
                    done(
                        job,
                        view,
                        pix,
                        work,
                        t0.elapsed().as_secs_f64() * 1000.0,
                        false,
                        patched,
                    )
                    .map(|d| (d, true))
                }),
            }))
        }));
        match begun {
            Ok(Ok(steps)) => {
                // A pan or an edit at this zoom builds on this render: no preview for it.
                self.last = Some((job.uid, job.page, job.view.scale));
                self.steps = Some(Stepping {
                    job: job.clone(),
                    fonts: figcraft_text::layout_generation(),
                    steps,
                    spent: 0.0,
                });
                drawn.map(|d| {
                    self.handed_over(&d);
                    Refined::Shown(d)
                })
            }
            Ok(Err(d)) => {
                // An image drawn now gets its number; one drawn in steps just before has it.
                let d = d.map(|(d, new)| if new { self.numbered(d, job.proof) } else { d });
                Some(Refined::Done(self.finished(job, d)))
            }
            Err(_) => {
                self.full.clear();
                Some(Refined::Done(None))
            }
        }
    }

    /// Record a render done at once in [`Self::refine_for`].
    fn finished(&mut self, job: &Job, d: Option<Done>) -> Option<Done> {
        if let Some(d) = &d {
            self.keep(job, d);
            if d.work == Work::Full {
                self.full_ms = d.ms;
            }
        }
        d
    }

    /// Whether a full render is being drawn band by band.
    pub fn stepping(&self) -> bool {
        self.steps.is_some()
    }
}

/// The coarse preview of the whole of `job`'s view, kept in `retained`.
pub fn preview_with(job: &Job, retained: &mut Retained) -> Option<Done> {
    let view = coarse_view(&job.view);
    guarded(retained, |r| run(job, &view, r, true))
}

/// `d` numbered as the answer to request `seq`.
fn answering(d: Done, seq: u64) -> Done {
    Done { seq, ..d }
}

/// Of two finished renders, the one to show: the newer request's, and of one request's the refined
/// image (the watchdog's preview can arrive after it).
pub fn better(a: Option<Done>, b: Done) -> Done {
    match a {
        Some(a) if a.seq > b.seq || (a.seq == b.seq && !a.coarse && b.coarse) => a,
        _ => b,
    }
}

/// Run `f` on `retained`; after a panic, forget the image it may have left half drawn.
fn guarded(retained: &mut Retained, f: impl FnOnce(&mut Retained) -> Option<Done>) -> Option<Done> {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(retained))) {
        Ok(d) => d,
        Err(_) => {
            retained.clear();
            None
        }
    }
}

pub struct Worker {
    tx: std::sync::mpsc::Sender<(u64, Job)>,
    rx: std::sync::mpsc::Receiver<Done>,
    /// Jobs submitted so far.
    submitted: u64,
    /// The newest job the thread is done with: rendered (or skipped for a newer one) and the UI
    /// woken for it.
    finished: Arc<std::sync::atomic::AtomicU64>,
    /// The watchdog is drawing a late preview, or has one to hand over and wake the UI for.
    previewing: Arc<std::sync::atomic::AtomicBool>,
    /// The images around the view ([`Surround`]) from their thread.
    surround_rx: std::sync::mpsc::Receiver<Done>,
    /// The newest request handed to the surround thread, and the newest it is done with (its image
    /// handed over and the UI woken, or none needed).
    surround_asked: Arc<std::sync::atomic::AtomicU64>,
    surround_done: Arc<std::sync::atomic::AtomicU64>,
}

impl Worker {
    /// Start the worker; `wake` asks the UI to draw again (it runs on the render threads).
    pub fn new(wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self::with_renders(wake, Renders::default())
    }

    pub(crate) fn with_renders(
        wake: impl Fn() + Send + Sync + 'static,
        mut renders: Renders,
    ) -> Self {
        let (tx, jobs) = std::sync::mpsc::channel::<(u64, Job)>();
        let (done_tx, rx) = std::sync::mpsc::channel::<Done>();
        let finished = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let done_with = finished.clone();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        // The request being rendered from scratch without a preview, and when it started, for the
        // watchdog; the newest request refined so far.
        let (watch, watched) = std::sync::mpsc::channel::<(u64, Job, std::time::Instant)>();
        let refined = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let refined_seen = refined.clone();
        let previewing = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let busy = previewing.clone();
        let watchdog_busy = previewing.clone();
        let (late_tx, late_rx) = std::sync::mpsc::channel::<(u64, u64, NodeId, View)>();
        let (preview_tx, preview_wake) = (done_tx.clone(), wake.clone());
        let watchdog = std::thread::Builder::new()
            .name("spool-render-preview".into())
            .stack_size(figcraft_render::RENDER_STACK)
            .spawn(move || {
                let mut retained = Retained::default();
                let after = std::time::Duration::from_secs_f64(PREVIEW_AFTER_MS / 1000.0);
                while let Ok((mut seq, mut job, mut started)) = watched.recv() {
                    // Wait out the threshold; a newer arming means that render is over.
                    loop {
                        match watched.recv_timeout(after.saturating_sub(started.elapsed())) {
                            Ok(newer) => (seq, job, started) = newer,
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => break,
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                        }
                    }
                    // Busy from before it looks at the render until its preview is handed over and
                    // the UI woken, so `in_flight` holds until then: once the full render is done
                    // (stored before the render thread's `finished`), this sees it and hands over
                    // nothing.
                    busy.store(true, std::sync::atomic::Ordering::SeqCst);
                    let still_rendering =
                        || refined_seen.load(std::sync::atomic::Ordering::SeqCst) < seq;
                    let mut sent = true;
                    if still_rendering() {
                        if let Some(d) = preview_with(&job, &mut retained) {
                            if still_rendering() {
                                let _ = late_tx.send((seq, d.uid, d.page, d.view.clone()));
                                sent = preview_tx.send(answering(d, seq)).is_ok();
                                preview_wake();
                            }
                        }
                    }
                    busy.store(false, std::sync::atomic::Ordering::SeqCst);
                    if !sent {
                        break;
                    }
                }
            });
        if let Err(e) = watchdog {
            eprintln!("render preview thread: {e}");
        }
        // The image around the view, on a thread of its own so it never holds up the canvas image:
        // the render thread hands it each request it has refined, the newest queued one wins.
        let (around_tx, around) = std::sync::mpsc::channel::<(u64, Job)>();
        let (surround_tx, surround_rx) = std::sync::mpsc::channel::<Done>();
        let surround_wake = wake.clone();
        let surround_asked = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let surround_done = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let (asked, surrounded) = (surround_asked.clone(), surround_done.clone());
        let surrounding = std::thread::Builder::new()
            .name("spool-render-surround".into())
            .stack_size(figcraft_render::RENDER_STACK)
            .spawn(move || {
                let mut surround = Surround::default();
                while let Ok((mut seq, mut job)) = around.recv() {
                    while let Ok(newer) = around.try_recv() {
                        (seq, job) = newer;
                    }
                    if let Some(d) = surround.render(&job) {
                        if surround_tx.send(d).is_err() {
                            break;
                        }
                        surround_wake();
                    }
                    surrounded.store(seq, std::sync::atomic::Ordering::SeqCst);
                }
            });
        if let Err(e) = surrounding {
            eprintln!("render surround thread: {e}");
        }
        let spawned = std::thread::Builder::new()
            .name("spool-render".into())
            .stack_size(figcraft_render::RENDER_STACK)
            .spawn(move || {
                let mut next = None;
                loop {
                    let Some((mut seq, mut job)) = next.take().or_else(|| jobs.recv().ok()) else {
                        break;
                    };
                    // Skip to the newest queued job.
                    while let Ok(newer) = jobs.try_recv() {
                        (seq, job) = newer;
                    }
                    if let Some(d) = renders.preview(&job) {
                        if done_tx.send(answering(d, seq)).is_err() {
                            break;
                        }
                        wake();
                        // A newer request makes refining this one moot: it gets its own preview.
                        // Wait for one as the browser does ([`SETTLE_MS`], or the last full
                        // render's time when shorter): a full render can't be stopped, so one
                        // started between two steps of a zoom held every later step up for as
                        // long as it took.
                        let wait = std::time::Duration::try_from_secs_f64(
                            renders.full_ms_so_far() / 1000.0,
                        )
                        .map_or(std::time::Duration::ZERO, |full| {
                            full.min(std::time::Duration::from_millis(SETTLE_MS))
                        });
                        match jobs.recv_timeout(wait) {
                            Ok(newer) => {
                                next = Some(newer);
                                continue;
                            }
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    if renders.wants_late_preview(&job) {
                        // Without the watchdog (it failed to start) there is just no preview.
                        let _ = watch.send((seq, job.clone(), std::time::Instant::now()));
                    }
                    let done = renders.refine(&job);
                    refined.store(seq, std::sync::atomic::Ordering::SeqCst);
                    if done.is_none() {
                        while watchdog_busy.load(std::sync::atomic::Ordering::SeqCst) {
                            std::thread::sleep(std::time::Duration::from_millis(1));
                        }
                    }
                    for (shown_for, uid, page, view) in late_rx.try_iter() {
                        if shown_for == seq && done.is_none() {
                            renders.late_preview_stayed(uid, page, view);
                        }
                    }
                    let refined_job = done.is_some();
                    if let Some(d) = done {
                        if done_tx.send(answering(d, seq)).is_err() {
                            break;
                        }
                    }
                    if refined_job && job.highlighter_generation.is_none() {
                        // Asked before the send (and before this request counts as done), so
                        // `in_flight` holds until the surround thread is done with it. Without
                        // that thread (it failed to start) the page colour shows past the edge.
                        asked.store(seq, std::sync::atomic::Ordering::SeqCst);
                        if around_tx.send((seq, job)).is_err() {
                            asked.store(0, std::sync::atomic::Ordering::SeqCst);
                        }
                    }
                    wake();
                    done_with.store(seq, std::sync::atomic::Ordering::SeqCst);
                }
            });
        if let Err(e) = spawned {
            eprintln!("render thread: {e}");
        }
        Self {
            tx,
            rx,
            submitted: 0,
            finished,
            previewing,
            surround_rx,
            surround_asked,
            surround_done,
        }
    }

    pub fn submit(&mut self, job: Job) {
        if self.tx.send((self.submitted + 1, job)).is_ok() {
            self.submitted += 1;
        }
    }

    /// Whether a submitted job is still rendering or hasn't woken the UI yet, the watchdog's late
    /// preview and the image around the view included (a finished image may still wait for
    /// [`Self::poll`] or [`Self::surround`]).
    pub fn in_flight(&self) -> bool {
        use std::sync::atomic::Ordering::SeqCst;
        self.finished.load(SeqCst) < self.submitted
            || self.previewing.load(SeqCst)
            || self.surround_done.load(SeqCst) < self.surround_asked.load(SeqCst)
    }

    /// The best of the renders finished since the last poll ([`better`]).
    pub fn poll(&mut self) -> Option<Done> {
        let mut best = None;
        while let Ok(d) = self.rx.try_recv() {
            best = Some(better(best, d));
        }
        best
    }

    /// The newest image around the view ([`Surround`]) finished since the last call.
    pub fn surround(&mut self) -> Option<Done> {
        self.surround_rx.try_iter().last()
    }

    /// Tell the worker which of its images the canvas's texture holds ([`Done::frame`]; `None`:
    /// none of them, or not for sure). Kept for the stepwise renderer a canvas drives with
    /// [`Renders::refine_for`]; the worker itself always draws whole images.
    pub fn texture_holds(&mut self, _frame: Option<u64>) {}
}

/// Render synchronously from scratch (tests, screenshots).
pub fn render_now(job: &Job) -> Option<Done> {
    run(job, &job.view, &mut Retained::default(), false)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use figcraft_doc::NodeKind;

    use super::*;

    /// A document with one page and one rectangle on it.
    fn document() -> Option<(Arc<Document>, NodeId)> {
        let mut doc = Document::new("render-worker");
        let page = doc.first_page()?;
        doc.create(page, NodeKind::Rectangle, "R", 20.0, 20.0, 40.0, 30.0)
            .ok()?;
        Some((Arc::new(doc), page))
    }

    fn view(width: u32, height: u32, scale: f64) -> View {
        View {
            origin: (0.0, 0.0),
            scale,
            width,
            height,
        }
    }

    fn job(doc: Arc<Document>, page: NodeId) -> Job {
        Job {
            doc,
            page,
            view: view(120, 90, 1.0),
            outline: false,
            outline_extras: figcraft_render::Outline::default(),
            outlined: Vec::new(),
            skip: Vec::new(),
            solo: None,
            proof: false,
            dots: None,
            dark_sections: false,
            uid: 1,
            highlighter_generation: None,
            live: figcraft_render::Live::default(),
            zoom_preview: true,
            at: Instant::now(),
        }
    }

    fn fake_image() -> Arc<RenderImage> {
        let pixmap = Pixmap::new(1, 1).expect("a one pixel pixmap");
        to_render_image(&pixmap).expect("a pixmap converts")
    }

    // --- views ---------------------------------------------------------------

    #[test]
    fn a_coarse_view_shows_the_same_area_with_fewer_pixels() {
        let v = view(800, 600, 8.0);
        let coarse = coarse_view(&v);
        assert_eq!(coarse.origin, v.origin);
        assert_eq!(coarse.scale, 2.0);
        assert_eq!((coarse.width, coarse.height), (200, 150));
    }

    #[test]
    fn a_coarse_view_never_collapses_to_nothing() {
        let coarse = coarse_view(&view(1, 1, 1.0));
        assert_eq!((coarse.width, coarse.height), (1, 1));
    }

    #[test]
    fn the_surround_view_spans_three_views_around_the_view() {
        let v = view(400, 300, 4.0);
        let around = surround_view(&v);
        let coarse = coarse_view(&v);
        assert_eq!(around.scale, coarse.scale);
        assert_eq!(around.width, coarse.width * 3);
        assert_eq!(around.height, coarse.height * 3);
        let (a, inner) = (around.page_rect(), v.page_rect());
        assert!(a.x0 <= inner.x0 && a.y0 <= inner.y0 && a.x1 >= inner.x1 && a.y1 >= inner.y1);
        assert!(reaches(&around, &v));
    }

    #[test]
    fn a_surround_that_is_only_the_view_does_not_reach_it() {
        let v = view(400, 300, 4.0);
        assert!(!reaches(&v, &v));
    }

    #[test]
    fn a_view_is_the_same_bit_for_bit() {
        let a = view(10, 10, 1.0);
        assert!(same_view(&a, &a.clone()));
        let mut signed_zero = a.clone();
        signed_zero.origin = (-0.0, 0.0);
        let mut zero = a.clone();
        zero.origin = (0.0, 0.0);
        assert!(!same_view(&signed_zero, &zero));
    }

    // --- what to show --------------------------------------------------------

    fn done_with(
        image: &Arc<RenderImage>,
        page: NodeId,
        seq: u64,
        coarse: bool,
        frame: u64,
    ) -> Done {
        Done {
            image: Pixels::Whole(image.clone()),
            frame,
            view: view(10, 10, 1.0),
            ms: 0.0,
            work: Work::Full,
            uid: 1,
            page,
            highlighter_generation: None,
            coarse,
            skipped: false,
            at: Instant::now(),
            seq,
        }
    }

    #[test]
    fn the_newer_request_wins_and_the_refined_image_beats_the_preview() {
        let (_, page) = document().expect("a document");
        let image = fake_image();
        let make = |seq, coarse, frame| done_with(&image, page, seq, coarse, frame);
        assert_eq!(better(Some(make(1, false, 1)), make(2, true, 2)).seq, 2);
        assert_eq!(better(Some(make(2, true, 0)), make(2, false, 1)).frame, 1);
        assert_eq!(better(Some(make(2, false, 1)), make(2, true, 0)).frame, 1);
    }

    #[test]
    fn the_same_settings_ignore_the_origin_but_not_the_zoom() {
        let (doc, page) = document().expect("a document");
        let a = job(doc, page);
        let moved = Job {
            view: View {
                origin: (10.0, 20.0),
                ..a.view.clone()
            },
            ..a.clone()
        };
        assert!(same_settings(&a, &moved));
        let zoomed = Job {
            view: View {
                scale: 2.0,
                ..a.view.clone()
            },
            ..a.clone()
        };
        assert!(!same_settings(&a, &zoomed));
        let skipped = Job {
            skip: vec![a.page],
            ..a.clone()
        };
        assert!(!same_settings(&a, &skipped));
    }

    #[test]
    fn the_same_request_needs_the_same_document_and_view() {
        let (doc, page) = document().expect("a document");
        let a = job(doc, page);
        let fonts = figcraft_text::layout_generation();
        assert!(same_request(&a, fonts, &a.clone()));
        let moved = Job {
            view: View {
                origin: (10.0, 20.0),
                ..a.view.clone()
            },
            ..a.clone()
        };
        assert!(
            !same_request(&a, fonts, &moved),
            "a pan is not the same request"
        );
        let (other, _) = document().expect("a document");
        let another = Job {
            doc: other,
            ..a.clone()
        };
        assert!(!same_request(&a, fonts, &another));
    }

    // --- the image -----------------------------------------------------------

    #[test]
    fn a_done_names_the_job_it_answers() {
        let (doc, page) = document().expect("a document");
        let job = job(doc, page);
        let mut pix = Pixmap::new(4, 3).expect("a 4x3 pixmap");
        pix.fill(tiny_skia::Color::from_rgba8(10, 20, 30, 255));
        let d = done(&job, job.view.clone(), &pix, Work::Full, 2.5, false, None).expect("an image");
        assert_eq!(d.uid, job.uid);
        assert_eq!(d.page, job.page);
        assert_eq!(d.at, job.at);
        assert_eq!(d.seq, 0);
        assert_eq!(d.frame, 0);
        assert_eq!(d.ms, 2.5);
        assert!(!d.coarse);
        assert!(!d.skipped);
        assert!(matches!(d.image, Pixels::Whole(_)));
        assert!(d.image.whole().is_some());
    }

    #[test]
    fn a_patched_render_hands_over_only_the_areas_that_changed() {
        let (doc, page) = document().expect("a document");
        let job = job(doc, page);
        let pix = Pixmap::new(4, 4).expect("a 4x4 pixmap");
        let d = done(
            &job,
            job.view.clone(),
            &pix,
            Work::Partial { pixels: 4 },
            1.0,
            false,
            Some(&[[1, 1, 2, 2]]),
        )
        .expect("an image");
        match d.image {
            Pixels::Patches(parts) => {
                assert_eq!(parts.len(), 1);
                assert_eq!(parts[0].0, [1, 1]);
            }
            Pixels::Whole(_) => panic!("the patch was handed over whole"),
        }
    }

    #[test]
    fn a_patch_that_falls_outside_the_image_is_handed_over_whole() {
        let (doc, page) = document().expect("a document");
        let job = job(doc, page);
        let pix = Pixmap::new(4, 4).expect("a 4x4 pixmap");
        let d = done(
            &job,
            job.view.clone(),
            &pix,
            Work::Partial { pixels: 4 },
            1.0,
            false,
            Some(&[[3, 2, 4, 3]]),
        )
        .expect("an image");
        assert!(matches!(d.image, Pixels::Whole(_)));
    }

    #[test]
    fn a_soft_proof_is_always_handed_over_whole() {
        let (doc, page) = document().expect("a document");
        let mut job = job(doc, page);
        job.proof = true;
        let pix = Pixmap::new(4, 4).expect("a 4x4 pixmap");
        let d = done(
            &job,
            job.view.clone(),
            &pix,
            Work::Partial { pixels: 4 },
            1.0,
            false,
            Some(&[[1, 1, 2, 2]]),
        )
        .expect("an image");
        assert!(matches!(d.image, Pixels::Whole(_)));
    }

    // --- the renders state ---------------------------------------------------

    #[test]
    fn a_first_render_is_full_and_numbered() {
        let (doc, page) = document().expect("a document");
        let mut renders = Renders::with_threshold(f64::INFINITY);
        let first = renders.refine(&job(doc, page)).expect("a first render");
        assert_eq!(first.frame, 1);
        assert_eq!(first.work, Work::Full);
        assert!(!first.coarse);
    }

    #[test]
    fn a_zoom_out_gets_a_coarse_preview_before_the_full_render() {
        let (doc, page) = document().expect("a document");
        let mut renders = Renders::with_threshold(0.0);
        let job = job(doc, page);
        renders.refine(&job).expect("a first render");
        let zoomed = Job {
            view: View {
                scale: 0.5,
                ..job.view.clone()
            },
            ..job.clone()
        };
        let coarse = coarse_view(&zoomed.view);
        let preview = renders.preview(&zoomed).expect("a preview");
        assert!(preview.coarse);
        assert_eq!(preview.view.scale, coarse.scale);
        assert!(preview.view.width >= coarse.width && preview.view.width <= coarse.width + 1);
        let full = renders.refine(&zoomed).expect("a full render");
        assert_eq!(full.frame, 2);
    }

    #[test]
    fn a_zoom_in_does_not_replace_a_sharper_kept_image_with_a_preview() {
        let (doc, page) = document().expect("a document");
        let mut renders = Renders::with_threshold(0.0);
        let job = job(doc, page);
        renders.refine(&job).expect("a first render");
        let zoomed = Job {
            view: View {
                scale: 2.0,
                ..job.view.clone()
            },
            ..job.clone()
        };
        assert!(renders.preview(&zoomed).is_none());
    }

    #[test]
    fn a_slow_threshold_keeps_zooms_unpreviewed() {
        let (doc, page) = document().expect("a document");
        let mut renders = Renders::with_threshold(f64::INFINITY);
        let job = job(doc, page);
        renders.refine(&job).expect("a first render");
        let zoomed = Job {
            view: View {
                scale: 0.5,
                ..job.view.clone()
            },
            ..job.clone()
        };
        assert!(renders.preview(&zoomed).is_none());
        assert!(renders.wants_late_preview(&zoomed));
    }

    #[test]
    fn the_same_request_twice_is_reused_and_still_numbered() {
        let (doc, page) = document().expect("a document");
        let mut renders = Renders::default();
        let job = job(doc, page);
        let first = renders.refine(&job).expect("a first render");
        let second = renders.refine(&job).expect("a second render");
        assert_eq!(second.work, Work::Reused);
        assert_eq!(second.frame, first.frame + 1);
    }

    #[test]
    fn the_refine_gate_sees_the_render() {
        let (doc, page) = document().expect("a document");
        let mut renders =
            Renders::default().with_refine_gate(Arc::new(|_job: &Job, done: Option<Done>| done));
        assert!(renders.refine(&job(doc, page)).is_some());
    }

    // --- steps ---------------------------------------------------------------

    #[test]
    fn a_stepwise_render_finishes_in_one_call_with_a_large_budget() {
        let (doc, page) = document().expect("a document");
        let mut renders = Renders::default();
        match renders.refine_for(&job(doc, page), f64::INFINITY, None) {
            Refined::Done(Some(d)) => {
                assert_eq!(d.work, Work::Full);
                assert_eq!(d.frame, 1);
                assert!(!renders.stepping());
            }
            _ => panic!("the render did not finish"),
        }
    }

    #[test]
    fn a_spent_budget_asks_for_the_next_frame() {
        let (doc, page) = document().expect("a document");
        let mut renders = Renders::default();
        let job = job(doc, page);
        match renders.refine_for(&job, 0.0, None) {
            Refined::More => assert!(renders.stepping()),
            _ => panic!("a zero budget finished the render"),
        }
        match renders.refine_for(&job, f64::INFINITY, None) {
            Refined::Done(Some(d)) => assert_eq!(d.frame, 1),
            _ => panic!("the render did not finish"),
        }
    }

    // --- the surround image --------------------------------------------------

    #[test]
    fn the_surround_reuses_its_image_until_the_view_leaves_it() {
        let (doc, page) = document().expect("a document");
        let job = job(doc, page);
        let mut surround = Surround::default();
        assert!(surround.render(&job).is_some(), "no first surround image");
        assert!(
            surround.render(&job).is_none(),
            "the same view was drawn again"
        );
        let near = Job {
            view: View {
                origin: (5.0, 5.0),
                ..job.view.clone()
            },
            ..job.clone()
        };
        assert!(
            surround.render(&near).is_none(),
            "a small pan redrew the surround"
        );
        let far = Job {
            view: View {
                origin: (500.0, 500.0),
                ..job.view.clone()
            },
            ..job.clone()
        };
        assert!(
            surround.render(&far).is_some(),
            "the surround did not follow a far pan"
        );
    }

    #[test]
    fn the_surround_is_skipped_in_pixel_preview() {
        let (doc, page) = document().expect("a document");
        let mut job = job(doc, page);
        job.zoom_preview = false;
        assert!(Surround::default().render(&job).is_none());
    }

    // --- the worker ----------------------------------------------------------

    /// Waits for a render and for the worker to be quiet, returning the best image seen.
    fn await_done(worker: &mut Worker) -> Option<Done> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut best: Option<Done> = None;
        while Instant::now() < deadline {
            if let Some(d) = worker.poll() {
                best = Some(match best.take() {
                    Some(b) => better(Some(b), d),
                    None => d,
                });
            }
            if best.is_some() && !worker.in_flight() {
                if let Some(d) = worker.poll() {
                    best = Some(match best.take() {
                        Some(b) => better(Some(b), d),
                        None => d,
                    });
                }
                return best;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        best
    }

    #[test]
    fn a_submitted_job_reaches_the_draw_side() {
        let (doc, page) = document().expect("a document");
        let mut worker = Worker::new(|| {});
        worker.submit(job(doc, page));
        let done = await_done(&mut worker).expect("a render within ten seconds");
        assert_eq!(done.seq, 1);
        assert_eq!(done.page, page);
        assert!(!done.coarse);
        assert!(
            worker.surround().is_some(),
            "no image around the view was drawn"
        );
    }

    #[test]
    fn a_burst_of_submits_ends_on_the_newest_request() {
        let (doc, page) = document().expect("a document");
        let mut worker = Worker::new(|| {});
        for step in 0..8u32 {
            let mut j = job(doc.clone(), page);
            j.view.origin = (f64::from(step), 0.0);
            worker.submit(j);
        }
        let done = await_done(&mut worker).expect("a render within ten seconds");
        assert_eq!(done.seq, 8, "an older request was the one shown");
    }

    #[test]
    fn a_wake_hook_runs_on_every_published_frame() {
        let (doc, page) = document().expect("a document");
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hook = woken.clone();
        let mut worker = Worker::new(move || {
            hook.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        worker.submit(job(doc, page));
        await_done(&mut worker).expect("a render within ten seconds");
        assert!(
            woken.load(std::sync::atomic::Ordering::Relaxed) >= 1,
            "the wake hook never ran"
        );
    }
}
