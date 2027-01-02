//! Steps the whole player frame by frame on a real GPU and reads back the
//! pixels and the element tree of the same frame, with motion and glass on.
//!
//! Send input with the raw edges below. Rune's own click helpers finish every
//! animation first, so a second click would never interrupt the first.
//!
//! Glass is only drawn on a confirmed hardware GPU. `Rig::new` refuses any other
//! adapter with an error starting `NOT RUN`, and callers must fail on it.
mod gpu;

use std::cell::Cell;
use std::time::{Duration, Instant};

use rune::tooling::{HeadlessStepper, HeadlessStepperConfig, RgbaFrame};
use rune::{KeyEvent, RenderTier, RendererKind, Runtime};

use crate::{State, art, shell};

/// Largest step between neighbouring pixels, out of 255, that still counts as
/// diffuse. `gpu::Pair::check_controls` keeps both controls
/// well away from it.
const SHARP: f32 = 6.;
/// A step this large in the blank run is one of the bar's own controls.
const CONTROL: f32 = 4.;

thread_local! {
    static FAULT: Cell<Fault> = const { Cell::new(Fault::None) };
}

/// Faults the leak tests plant, to show that they would see them.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Fault {
    None,
    /// The bar lets the page under it through, tinted but without a blur.
    ClearBar,
}

/// Read by the bar.
pub(crate) fn fault() -> Fault {
    FAULT.get()
}

fn require_hardware(tier: RenderTier, adapter: &str) -> Result<(), String> {
    if tier == RenderTier::HardwareGpu {
        Ok(())
    } else {
        Err(format!(
            "NOT RUN: glass needs a hardware GPU, found {adapter} ({tier:?})"
        ))
    }
}

struct Rig {
    stepper: HeadlessStepper<State>,
    adapter: String,
}

impl Rig {
    fn new(state: State, config: HeadlessStepperConfig) -> Result<Self, String> {
        let mut stepper = HeadlessStepper::new(shell::app(state), config)
            .map_err(|e| format!("NOT RUN: no offscreen GPU: {e}"))?;
        // The stepper leaves the tier unset, which selects the flat bar. Report
        // the adapter it really draws with, as the desktop host does.
        let info = stepper.gpu().adapter.get_info();
        let adapter = format!("{} on {:?}", info.name, info.backend);
        let tier = rune::render::render_tier_for_adapter(&info);
        require_hardware(tier, &adapter)?;
        let rt = stepper.runtime_mut();
        rt.set_renderer_kind(RendererKind::Gpu);
        rt.set_render_tier(Some(tier));
        rt.core_mut()
            .set_gpu_adapter_info(Some(std::sync::Arc::new(info)));
        Ok(Self { stepper, adapter })
    }

    fn rt(&mut self) -> &mut Runtime<State> {
        self.stepper.runtime_mut()
    }

    fn step(&mut self) {
        self.stepper.step_frame().expect("step a frame");
        let rt = self.stepper.runtime();
        assert!(rt.panic_report().is_none() && !rt.state.quit);
    }

    /// Wait for the artwork, which decodes in real time, then for the motion.
    /// Only the result is painted.
    fn rest(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut still = 0;
        while still < 4 {
            assert!(Instant::now() < deadline, "the window never came to rest");
            let moving = self.rt().step_headless(0.1);
            let s = self.stepper.state();
            if !art::perf_ready(s) {
                std::thread::park_timeout(Duration::from_millis(2));
            }
            still = if moving || !art::perf_ready(s) || crate::probe::travels(s) {
                0
            } else {
                still + 1
            };
        }
        self.step();
    }

    fn point_at(&mut self, key: &str) -> (f32, f32) {
        let (x, y) = self
            .rt()
            .find(key)
            .unwrap_or_else(|| panic!("no {key} to point at"));
        self.rt().pointer_move(x, y);
        (x, y)
    }

    /// Press and release one frame apart, wherever the animations have got to.
    fn press(&mut self, key: &str) {
        let (x, y) = self.point_at(key);
        self.rt().pointer_down(x, y);
        self.step();
        self.rt().pointer_up(x, y);
    }

    fn key(&mut self, event: KeyEvent) {
        super::tap(self.rt(), event);
    }

    fn pixels(&mut self) -> RgbaFrame {
        self.stepper.read_rgba_buffer().expect("read the frame")
    }

    fn bar(&mut self) -> [f32; 4] {
        self.rt().presented("player-bar").expect("no player bar").0
    }

    /// The brightness inside the bar, clear of its border, its round corners and
    /// the cover, whose picture comes from another thread.
    fn under_bar(&mut self, frame: &RgbaFrame) -> Patch {
        let [x, y, w, h] = self.bar();
        let scale = self.stepper.scale();
        let [cover, _, side] = crate::controls::cover_slot((w + 2. * x, 0.));
        let left = cover + side + 12. - x;
        Patch::cut(frame, [x + left, y + 2., w - left - 20., h - 4.], scale)
    }

    /// Where the keyed layers were painted in the last frame, bottom first.
    /// Unlike `find`, this includes the copies Rune keeps while they fade out.
    fn layers(&mut self) -> Vec<Layer> {
        let rt = self.rt();
        let elements = rt.elements();
        let core = rt.core();
        let order = core.paint.layer_paint_order();
        let nodes = &core.tree.nodes;
        // Rune leaves the list empty while tree order is paint order.
        let place = |i: usize| {
            if order.is_empty() {
                Some(i)
            } else {
                order.iter().position(|&n| n as usize == i)
            }
        };
        let mut layers: Vec<_> = nodes
            .iter()
            .enumerate()
            .filter_map(|(i, node)| {
                let key = ["page-body", "now-field", "player-bar"]
                    .into_iter()
                    .find(|k| node.key.as_deref() == Some(k))?;
                let exiting = core.subtree_exiting(i);
                let shown = elements
                    .iter()
                    .find(|e| e.key.as_deref() == Some(key) && e.exiting == exiting)?;
                Some((
                    place(i)?,
                    Layer {
                        key,
                        exiting,
                        opacity: shown.opacity * shown.layer_opacity,
                    },
                ))
            })
            .collect();
        layers.sort_by_key(|(place, _)| *place);
        layers.into_iter().map(|(_, layer)| layer).collect()
    }
}

struct Layer {
    key: &'static str,
    exiting: bool,
    opacity: f32,
}

impl std::fmt::Display for Layer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = if self.exiting { " exiting" } else { "" };
        write!(f, "{}{state} {:.2}", self.key, self.opacity)
    }
}

/// A rectangle of brightness values from 0 to 255.
struct Patch {
    width: usize,
    luma: Vec<f32>,
}

impl Patch {
    fn cut(frame: &RgbaFrame, [x, y, w, h]: [f32; 4], scale: f32) -> Self {
        let px = |v: f32| (v * scale).round() as u32;
        let (left, right) = (px(x), px(x + w));
        let luma = (px(y)..px(y + h))
            .flat_map(|y| (left..right).map(move |x| (x, y)))
            .map(|(x, y)| {
                let [r, g, b, _] = frame.pixel(x, y).expect("the patch leaves the frame");
                0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)
            })
            .collect();
        Self {
            width: (right - left) as usize,
            luma,
        }
    }

    /// Whether the pixel is within two of an edge. In the blank run those are
    /// the bar's own controls, which cut holes in the wash behind them.
    fn beside_edges(&self) -> Vec<bool> {
        let (w, h) = (self.width, self.luma.len() / self.width);
        let mut near = vec![false; self.luma.len()];
        for y in 0..h {
            for x in 0..w {
                let here = self.luma[y * w + x];
                let step = |x: usize, y: usize| (self.luma[y * w + x] - here).abs() > CONTROL;
                if (x + 1 < w && step(x + 1, y)) || (y + 1 < h && step(x, y + 1)) {
                    for y in y.saturating_sub(2)..(y + 4).min(h) {
                        near[y * w + x.saturating_sub(2)..y * w + (x + 4).min(w)].fill(true);
                    }
                }
            }
        }
        near
    }

    /// What the marker alone adds to a run that differs in nothing else.
    fn minus(&self, blank: &Self) -> Signal {
        assert_eq!(
            (self.width, self.luma.len()),
            (blank.width, blank.luma.len())
        );
        let hidden = blank.beside_edges();
        let d: Vec<_> = self
            .luma
            .iter()
            .zip(&blank.luma)
            .map(|(a, b)| a - b)
            .collect();
        let mut signal = Signal {
            edge: 0.,
            peak: 0.,
            covered: hidden.iter().filter(|&&h| h).count() as f32 / hidden.len() as f32,
        };
        for (i, v) in d.iter().enumerate().filter(|(i, _)| !hidden[*i]) {
            signal.peak = signal.peak.max(v.abs());
            let across = (i + 1) % self.width != 0;
            for next in [across.then_some(i + 1), Some(i + self.width)] {
                if let Some(next) = next.filter(|&n| n < d.len() && !hidden[n]) {
                    signal.edge = signal.edge.max((v - d[next]).abs());
                }
            }
        }
        signal
    }
}

/// `edge` is the largest step between neighbours, high only for readable
/// shapes. `peak` is the largest difference and also sees a diffuse wash.
/// `covered` is the share of the bar left out beside its own controls.
#[derive(Clone, Copy, Debug)]
struct Signal {
    edge: f32,
    peak: f32,
    covered: f32,
}

impl Signal {
    fn sharp(self) -> bool {
        self.edge > SHARP
    }
}

#[test]
fn a_software_adapter_is_never_accepted_as_glass() {
    assert!(require_hardware(RenderTier::HardwareGpu, "card").is_ok());
    for tier in [RenderTier::SoftwareGpu, RenderTier::SoftwareCpu] {
        let why = require_hardware(tier, "WARP").unwrap_err();
        assert!(why.starts_with("NOT RUN") && why.contains("WARP"), "{why}");
    }
}

#[test]
fn only_an_edge_counts_as_sharp() {
    let patch = |f: fn(usize) -> f32| Patch {
        width: 64,
        luma: (0..64 * 4).map(|i| f(i % 64)).collect(),
    };
    let blank = patch(|_| 40.);
    let wash = patch(|x| 40. + x as f32).minus(&blank);
    assert!(!wash.sharp() && wash.peak > 60., "{wash:?}");
    let stripes = patch(|x| 40. + 30. * (x / 4 % 2) as f32).minus(&blank);
    assert!(stripes.sharp(), "{stripes:?}");

    // A control drawn over the wash is not a leak, and does not hide one
    // elsewhere in the bar.
    let button = patch(|x| if x < 8 { 200. } else { 40. });
    let hole = patch(|x| if x < 8 { 200. } else { 60. }).minus(&button);
    assert!(!hole.sharp() && hole.peak == 20., "{hole:?}");
    let leak = patch(|x| {
        if x < 8 {
            200.
        } else {
            40. + 30. * (x / 4 % 2) as f32
        }
    });
    assert!(leak.minus(&button).sharp());
}
