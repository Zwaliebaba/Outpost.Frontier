//! The graph library (`graph_library.cpp`): named curves of keys read from
//! the `[IGraph]` sections of the file the client INI's `igraph` key names
//! (`GraphLibraryLoad`), found by name (`GraphLibraryFind`) and evaluated
//! with a caller's parameter range mapped onto the curve's keys
//! (`IGraph::Evaluate`, `EvaluateColor`). The engine lights read their
//! attenuation, ambient and colour curves from it.
//!
//! The arithmetic follows the reference's x87 code: the mapped parameter
//! and the blend are kept in `f64`, the wrapped parameter of a caller's
//! range is stored to `f32` first (decision T11).

use std::sync::Arc;

use crate::ini::IniReader;

/// `kGraphClampMargin`: how far below its maximum a clamped parameter stops.
const CLAMP_MARGIN: f64 = 0.001;

/// The most keys a section can give (the reference's 0x400-key stack
/// array, which it fills without a bound; more are dropped here).
const MAX_POINTS: usize = 0x400;

/// A graph's key type (`type`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphElem {
    /// `INTEGER`: whole values.
    Integer = 1,
    /// `FLOAT`.
    Float = 2,
    /// `COLOR`: a packed 0xAARRGGBB value.
    Color = 3,
}

/// One key: its X and its value (a float for [`GraphElem::Float`], the
/// value's bits otherwise).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphPoint {
    /// X.
    pub x: f32,
    /// The value's 32 bits.
    pub bits: u32,
}

impl GraphPoint {
    fn value(self) -> f32 {
        f32::from_bits(self.bits)
    }
}

/// `FGraphRange`: a parameter range a caller maps onto the curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GraphRange {
    /// Clamp the parameter into `[min, max - 0.001]`; otherwise wrap it.
    pub clamp: bool,
    /// The range's start.
    pub min: f32,
    /// Its end.
    pub max: f32,
}

impl GraphRange {
    /// `GraphRangeWrap`: the parameter clamped into `[min, max - 0.001]`,
    /// or wrapped into `[0, max - min)`.
    #[must_use]
    pub fn wrap(&self, t: f32) -> f64 {
        if self.clamp {
            let t = if self.min < t { t } else { self.min };
            let limit = f64::from(self.max) - CLAMP_MARGIN;
            return if f64::from(t) < limit {
                f64::from(t)
            } else {
                limit
            };
        }
        #[allow(clippy::cast_possible_truncation)]
        let span = (f64::from(self.max) - f64::from(self.min)) as f32;
        let frac = (f64::from(t) - f64::from(self.min)) / f64::from(span);
        (frac - frac.floor()).abs() * f64::from(span)
    }

    /// `GraphRangeNormalize`: `(t - min) / (max - min)`.
    #[must_use]
    pub fn normalize(&self, t: f32) -> f64 {
        (f64::from(t) - f64::from(self.min)) / (f64::from(self.max) - f64::from(self.min))
    }
}

/// `GraphData`: one named curve.
#[derive(Clone, Debug, PartialEq)]
pub struct Graph {
    name: Vec<u8>,
    elem: GraphElem,
    points: Vec<GraphPoint>,
    /// The keys' X extent (always wrapping).
    range: GraphRange,
}

impl Graph {
    /// A curve of `points` (at least one; `None` for none, whose X extent
    /// the reference reads from a null buffer).
    #[must_use]
    pub fn new(name: &[u8], elem: GraphElem, points: Vec<GraphPoint>) -> Option<Self> {
        let first = points.first()?.x;
        let (mut min, mut max) = (first, first);
        for p in &points[1..] {
            min = if min < p.x { min } else { p.x };
            max = if max > p.x { max } else { p.x };
        }
        Some(Self {
            name: name.to_vec(),
            elem,
            points,
            range: GraphRange {
                clamp: false,
                min,
                max,
            },
        })
    }

    /// The nickname.
    #[must_use]
    pub fn name(&self) -> &[u8] {
        &self.name
    }

    /// The key type.
    #[must_use]
    pub fn elem(&self) -> GraphElem {
        self.elem
    }

    /// The keys.
    #[must_use]
    pub fn points(&self) -> &[GraphPoint] {
        &self.points
    }

    /// The parameter on the keys' X axis: the caller's range mapped onto
    /// the keys' extent, or the keys' own extent wrapped.
    fn key_x(&self, t: f32, caller: Option<&GraphRange>) -> f64 {
        match caller {
            Some(range) => {
                #[allow(clippy::cast_possible_truncation)]
                let wrapped = range.wrap(t) as f32;
                range.normalize(wrapped) * (f64::from(self.range.max) - f64::from(self.range.min))
                    + f64::from(self.range.min)
            }
            None => self.range.wrap(t),
        }
    }

    /// The two keys around `x` (`FindBracketingKeys`, interpolating).
    fn bracket(&self, x: f64) -> (GraphPoint, GraphPoint) {
        let keys = &self.points;
        let mut hi = keys.len() - 1;
        let mut lo = 0;
        if x <= f64::from(keys[0].x) {
            hi = 0;
        } else if x >= f64::from(keys[hi].x) {
            lo = hi;
        } else if hi > 1 {
            while hi - lo > 1 {
                let mid = usize::midpoint(hi, lo);
                if x < f64::from(keys[mid].x) {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
        }
        (keys[lo], keys[hi])
    }

    /// `IGraph::Evaluate`: the value at `t`, blended linearly between the
    /// keys around it (kept unrounded, as the reference returns it in ST0).
    #[must_use]
    pub fn evaluate(&self, t: f32, caller: Option<&GraphRange>) -> f64 {
        let x = self.key_x(t, caller);
        let (lo, hi) = self.bracket(x);
        let span = f64::from(hi.x) - f64::from(lo.x);
        let weight = if span > 0.0 {
            (f64::from(hi.x) - x) / span
        } else {
            1.0
        };
        (1.0 - weight) * f64::from(hi.value()) + f64::from(lo.value()) * weight
    }

    /// `IGraph::EvaluateColor`: the packed colour at `t`. The reference
    /// measures the weight from the low key but still puts its complement on
    /// the high key, so its colours run backwards between keys; kept.
    #[must_use]
    pub fn evaluate_color(&self, t: f32, caller: Option<&GraphRange>) -> u32 {
        let x = self.key_x(t, caller);
        let (lo, hi) = self.bracket(x);
        let span = f64::from(hi.x) - f64::from(lo.x);
        let weight = if span > 0.0 {
            (x - f64::from(lo.x)) / span
        } else {
            1.0
        };
        let hi_weight = 1.0 - weight;
        let channel = |shift: u32, mask: u32| {
            let h = f64::from((hi.bits >> shift) & mask);
            let l = f64::from((lo.bits >> shift) & mask);
            crate::num::trunc_to_i32(h * hi_weight + l * weight).cast_unsigned()
        };
        let red = channel(16, 0xff);
        let alpha = channel(24, 0xff);
        let green = channel(8, 0xff);
        let blue = channel(0, 0xff);
        let packed = ((red & 0xff) | (alpha << 8)) << 8;
        let packed = (packed | (green & 0xff)) << 8;
        (blue & 0xff) | packed
    }
}

/// The library: every curve loaded, in load order.
#[derive(Clone, Debug, Default)]
pub struct GraphLibrary {
    graphs: Vec<Arc<Graph>>,
    /// The reference's message boxes and warnings, in order.
    pub reports: Vec<String>,
}

impl GraphLibrary {
    /// The curves.
    #[must_use]
    pub fn graphs(&self) -> &[Arc<Graph>] {
        &self.graphs
    }

    /// `GraphLibraryLoad`: every `[IGraph]` section of the file. A section
    /// takes its `nickname`, then `type` starts its keys: every value after
    /// it is a `point`. A name the library has already is refused. Returns
    /// the number of curves made.
    pub fn load(&mut self, path: &[u8], contents: Vec<u8>) -> usize {
        let mut reader = IniReader::new();
        if !reader.open(path, contents) {
            self.reports.push(format!(
                "Error: unable to open IGraph file: {}",
                String::from_utf8_lossy(path)
            ));
            return 0;
        }
        let mut created = 0;
        while reader.read_header() {
            if !reader.is_header(b"IGraph") {
                continue;
            }
            let mut name: Vec<u8> = Vec::new();
            while reader.read_value() {
                if reader.is_value(b"nickname") {
                    name = reader.value_string();
                    name.truncate(0x7f);
                    continue;
                }
                if !reader.is_value(b"type") {
                    continue;
                }
                let type_name = reader.value_string();
                let elem = if type_name.eq_ignore_ascii_case(b"FLOAT") {
                    GraphElem::Float
                } else if type_name.eq_ignore_ascii_case(b"COLOR") {
                    GraphElem::Color
                } else if type_name.eq_ignore_ascii_case(b"INTEGER") {
                    GraphElem::Integer
                } else {
                    self.reports.push(format!(
                        "Error: invalid IGraph::ElemType: {}",
                        String::from_utf8_lossy(&type_name)
                    ));
                    continue;
                };
                let mut points = Vec::new();
                while reader.read_value() {
                    if reader.is_value(b"point") {
                        #[allow(clippy::cast_possible_truncation)]
                        let x = reader.value_float(0) as f32;
                        #[allow(clippy::cast_possible_truncation)]
                        let v = reader.value_float(1) as f32;
                        let bits = match elem {
                            GraphElem::Float => v.to_bits(),
                            _ => crate::num::trunc_to_i32(f64::from(v)).cast_unsigned(),
                        };
                        if points.len() < MAX_POINTS {
                            points.push(GraphPoint { x, bits });
                        }
                    } else {
                        self.reports.push(format!(
                            "Error: unknown IGraph parameter: {}",
                            String::from_utf8_lossy(&reader.line())
                        ));
                    }
                }
                let duplicate = self
                    .graphs
                    .iter()
                    .any(|g| g.name.eq_ignore_ascii_case(&name));
                match Graph::new(&name, elem, points) {
                    Some(graph) if !duplicate => {
                        self.graphs.push(Arc::new(graph));
                        created += 1;
                    }
                    _ => self.reports.push(format!(
                        "Error: unable to create IGraph object (duplicate?): {}",
                        String::from_utf8_lossy(&name)
                    )),
                }
            }
        }
        created
    }

    /// `GraphLibraryFind`: the curve of that name (ignoring case); `None`
    /// and a warning when there is none.
    pub fn find(&mut self, name: &[u8]) -> Option<Arc<Graph>> {
        let found = self
            .graphs
            .iter()
            .find(|g| g.name.eq_ignore_ascii_case(name))
            .cloned();
        if found.is_none() {
            self.reports.push(format!(
                "Client\\cmn\\GraphLibrary.cpp(435) : *** WARNING: GraphLib - failed to find '{}'\n",
                String::from_utf8_lossy(name)
            ));
        }
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &[u8] = b"[IGraph]\nnickname = DYNAMIC_DIRECTION\ntype = FLOAT\n\
point = 0, 1\npoint = 1, 0.96\npoint = 2, 0.84\npoint = 5, 0\n\
[IGraph]\nnickname = Flicker\ntype = COLOR\npoint = 0, -16776961\npoint = 1, -65536\n\
[IGraph]\nnickname = dynamic_direction\ntype = FLOAT\npoint = 0, 0\n";

    fn library() -> GraphLibrary {
        let mut lib = GraphLibrary::default();
        assert_eq!(lib.load(b"igraph.ini", FILE.to_vec()), 2);
        lib
    }

    #[test]
    fn a_duplicate_name_is_refused() {
        let lib = library();
        assert_eq!(lib.graphs().len(), 2);
        assert_eq!(lib.reports.len(), 1, "{:?}", lib.reports);
        assert!(lib.reports[0].contains("duplicate"));
    }

    #[test]
    fn the_keys_are_blended_over_the_callers_range() {
        let mut lib = library();
        let g = lib.find(b"dynamic_DIRECTION").expect("found ignoring case");
        // The keys' own extent [0, 5], wrapped.
        assert!((g.evaluate(0.5, None) - 0.98).abs() < 1e-6);
        assert!((g.evaluate(3.5, None) - 0.84 * 0.5).abs() < 1e-6);
        // A caller's clamped range [0, 100] onto [0, 5]: 20 is key 1.
        let reach = GraphRange {
            clamp: true,
            min: 0.0,
            max: 100.0,
        };
        assert!((g.evaluate(20.0, Some(&reach)) - 0.96).abs() < 1e-5);
        // Past the end it clamps just below the last key.
        assert!(g.evaluate(500.0, Some(&reach)) < 1e-3);
        assert!(lib.find(b"nothing").is_none());
        assert!(
            lib.reports
                .last()
                .is_some_and(|r| r.contains("failed to find 'nothing'"))
        );
    }

    #[test]
    fn colours_run_backwards_between_keys() {
        let mut lib = library();
        let g = lib.find(b"Flicker").expect("colour curve");
        assert_eq!(g.elem(), GraphElem::Color);
        // Keys 0xFF0000FF (blue) at 0 and 0xFFFF0000 (red) at 1: a quarter of
        // the way the weight 0.25 sits on the low key and 0.75 on the high.
        let range = GraphRange {
            clamp: true,
            min: 0.0,
            max: 1.0,
        };
        let c = g.evaluate_color(0.25, Some(&range));
        assert_eq!(c >> 24, 0xff);
        assert_eq!((c >> 16) & 0xff, 191, "red mostly from the high key");
        assert_eq!(c & 0xff, 63);
    }
}
