//! One pass over borrowed rows. Keep endpoint classifications only until the
//! final edge; the retained drawing has no repeated endpoint strings.
use super::{Header, Request};
use crate::analytics::{GraphExclusions, left_out_by_default, passes_decl_level_filter};
use hylla_model::EdgeFamily;
use hylla_storage::GraphVisitor;
use std::{collections::HashMap, sync::Mutex};

#[derive(Clone, Copy)]
enum Point {
    Drawn(u32),
    Background,
    Filtered,
}

#[derive(Default)]
struct Columns {
    points: HashMap<Box<str>, Point>,
    kinds: HashMap<String, u32>,
    point_kinds: Vec<u32>,
    flags: Vec<u8>,
    offsets: Vec<u32>,
    text: Vec<u8>,
    links: Vec<u32>,
    edge_kinds: Vec<u32>,
    edge_types: Vec<(EdgeFamily, Option<String>)>,
    excluded: GraphExclusions,
    error: Option<&'static str>,
}

pub(super) struct Drawing {
    request: Request,
    rows: Mutex<Columns>,
}

impl GraphVisitor for Drawing {
    fn begin(&self) {
        *self.rows.lock().expect("graph visitor") = Columns::default();
    }
    fn node(&self, id: &str, kind: &str, name: &str, enriched: bool) {
        let mut rows = self.rows.lock().expect("graph visitor");
        if rows.error.is_some() {
            return;
        }
        let allow = &self.request.kinds;
        let background = left_out_by_default(kind, allow, self.request.packages);
        let point = if background || !passes_decl_level_filter(kind, allow) {
            rows.excluded.nodes += 1;
            *rows
                .excluded
                .nodes_by_kind
                .entry(kind.to_owned())
                .or_default() += 1;
            if background {
                Point::Background
            } else {
                Point::Filtered
            }
        } else {
            // The renderer represents point indices as single-precision floats.
            if rows.flags.len() > 1 << 24 {
                rows.error = Some("Graph point index exceeds drawing precision");
                return;
            }
            let index = rows.flags.len() as u32;
            let code = if let Some(&n) = rows.kinds.get(kind) {
                n
            } else {
                let n = rows.kinds.len() as u32;
                rows.kinds.insert(kind.to_owned(), n);
                n
            };
            rows.point_kinds.push(code);
            rows.flags.push(u8::from(enriched));
            for value in [id, name] {
                let start = rows.text.len();
                if start + value.len() > u32::MAX as usize {
                    rows.error = Some("Graph text exceeds the 32-bit offset range");
                    return;
                }
                rows.offsets.push(start as u32);
                rows.text.extend_from_slice(value.as_bytes());
            }
            Point::Drawn(index)
        };
        if rows.points.insert(id.into(), point).is_some() {
            rows.error = Some("Duplicate node in published graph");
        }
    }
    fn edge(&self, from: &str, to: &str, family: EdgeFamily, relation: Option<&str>) {
        let mut rows = self.rows.lock().expect("graph visitor");
        if rows.error.is_some() {
            return;
        }
        let pair = (rows.points.get(from).copied(), rows.points.get(to).copied());
        match pair {
            (Some(Point::Background), _) | (_, Some(Point::Background)) => {
                rows.excluded.edges_left_out += 1;
                return;
            }
            (None, _) | (_, None) => rows.excluded.edges_dangling_unresolved += 1,
            (Some(Point::Filtered), _) | (_, Some(Point::Filtered)) => {
                rows.excluded.edges_dangling_filtered += 1
            }
            (Some(Point::Drawn(a)), Some(Point::Drawn(b))) => {
                if rows.edge_kinds.len() >= i32::MAX as usize {
                    rows.error = Some("Graph exceeds the chain index range");
                    return;
                }
                let code = rows
                    .edge_types
                    .iter()
                    .position(|(f, r)| *f == family && r.as_deref() == relation)
                    .unwrap_or_else(|| {
                        let n = rows.edge_types.len();
                        rows.edge_types.push((family, relation.map(str::to_owned)));
                        n
                    });
                rows.links.extend([a, b]);
                rows.edge_kinds.push(code as u32);
            }
        }
        if family == EdgeFamily::Contains
            && let Some(Point::Drawn(a)) = pair.0
        {
            rows.flags[a as usize] |= 2;
        }
    }
}

impl Drawing {
    pub(super) fn new(request: &Request) -> Self {
        Self {
            request: request.clone(),
            rows: Mutex::default(),
        }
    }
    pub(super) fn finish(self, token: String) -> Result<(Header, Vec<u8>), String> {
        let mut rows = self.rows.into_inner().map_err(|_| "Graph visitor failed")?;
        if let Some(error) = rows.error {
            return Err(error.into());
        }
        drop(rows.points);
        let n = rows.flags.len();
        let l = rows.edge_kinds.len();
        rows.offsets.push(rows.text.len() as u32);
        let mut names = vec![String::new(); rows.kinds.len()];
        for (name, code) in rows.kinds {
            names[code as usize] = name;
        }
        let mut bytes = Vec::with_capacity(21 * n + 12 * l + 4 + rows.text.len());
        // The canvas uses a 4096-unit space and a Vogel disc of radius 30%.
        let turn = std::f64::consts::PI * (3.0 - 5f64.sqrt());
        for i in 0..n {
            let radius = 1228.8 * ((i as f64 + 0.5) / n as f64).sqrt();
            let (y, x) = (i as f64 * turn).sin_cos();
            for v in [x, y] {
                bytes.extend_from_slice(&((2048.0 + v * radius) as f32).to_le_bytes());
            }
        }
        for column in [rows.links, rows.point_kinds, rows.edge_kinds, rows.offsets] {
            for value in column {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        bytes.extend_from_slice(&rows.flags);
        bytes.extend_from_slice(&rows.text);
        let header = Header {
            version: 1,
            token,
            snapshot: self.request.at.value(),
            preparation_ms: 0.0,
            node_total: n as u64,
            edge_total: l as u64
                + rows.excluded.edges_dangling_filtered
                + rows.excluded.edges_dangling_unresolved,
            link_count: l,
            byte_length: bytes.len(),
            kind_names: names,
            edge_types: rows.edge_types,
            excluded: rows.excluded,
            concept_groups: vec![],
        };
        Ok((header, bytes))
    }
}
