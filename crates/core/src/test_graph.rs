//! Small GRPH v13 graphs for the core's tests, laid out as the tiler writes them (a port of
//! web's graph-bytes fixture).
// Each test module reaches for its own few of these.
#![allow(dead_code)]

use crate::graph::{FORMAT_VERSION, Graph, GraphIdentity};

const HEADER_BYTES: usize = 640;
const DIRECTORY_AT: usize = 64;
const DIRECTORY_ENTRY_BYTES: usize = 12;
const SECTION_ALIGN: usize = 8;
const NO_GEOMETRY: u32 = 0xffff_ffff;
/// No durable identity: a crossing, link or ferry.
pub const NO_SOURCE_ID: u32 = 0xffff_ffff;
/// An edge with no street name.
pub const NAME_NONE: u16 = 0xffff;

const KIND_MASK: u8 = 0x7;
const SIDE_SHIFT: u8 = 3;
/// A sidewalk's kind byte.
pub const KIND_SIDEWALK: u8 = 0;
/// A crossing's kind byte.
pub const KIND_CROSSING: u8 = 1;
/// A link's kind byte.
pub const KIND_LINK: u8 = 2;
/// A footpath's kind byte.
pub const KIND_PATH: u8 = 3;
/// A ferry's kind byte.
pub const KIND_FERRY: u8 = 4;
/// A station access edge's kind byte.
pub const KIND_ACCESS: u8 = 5;
/// A boarding edge's kind byte.
pub const KIND_BOARD: u8 = 6;
/// A ride edge's kind byte.
pub const KIND_RIDE: u8 = 7;
const TUNNEL_FLAG: u8 = 0x10;

const SECTIONS: [&str; 35] = [
    "nodeQx",
    "nodeQy",
    "nodeComponent",
    "nodeMidRoadway",
    "csr",
    "adjacency",
    "edgeNodeA",
    "edgeNodeB",
    "edgeLength",
    "edgeGeomOffset",
    "edgeGeomCount",
    "edgeNameId",
    "edgeDurationSeconds",
    "edgeKindSide",
    "edgeFlags",
    "edgeCover",
    "edgeLandmark",
    "edgeArt",
    "edgeHighway",
    "edgeCommercial",
    "edgeDirectCanopy",
    "edgeIndustrial",
    "edgeHistoric",
    "edgeBridge",
    "edgeAscent",
    "edgeDescent",
    "edgeSourceId",
    "edgeOrdinal",
    "ferryEdges",
    "transitEdges",
    "boardEdges",
    "names",
    "geometry",
    "ferryEndpoints",
    "transitTables",
];

/// A node, in quantized units of the graph's scale from its origin.
#[derive(Clone, Copy, Debug, Default)]
pub struct NodeSpec {
    /// Quantized longitude offset.
    pub qx: i32,
    /// Quantized latitude offset.
    pub qy: i32,
    /// The connected component.
    pub component: u16,
}

/// An edge; every byte column left at its default reads as zero.
#[derive(Clone, Debug)]
pub struct EdgeSpec {
    /// The first end.
    pub a: u32,
    /// The second end.
    pub b: u32,
    /// The kind byte's low three bits.
    pub kind: u8,
    /// The stored side, 0 for none.
    pub side: u8,
    /// Geodesic meters.
    pub length: f32,
    /// Quantized vertices; None is the straight line between the ends.
    pub geometry: Option<Vec<(i32, i32)>>,
    /// The street name's index.
    pub name_id: u16,
    /// A ferry's or a transit edge's seconds.
    pub duration_seconds: u16,
    /// Tree cover, 0..=254.
    pub cover: u8,
    /// The flags byte.
    pub flags: u8,
    /// The landmark byte.
    pub landmark: u8,
    /// The public art byte.
    pub art: u8,
    /// The highway byte.
    pub highway: u8,
    /// The commercial byte.
    pub commercial: u8,
    /// The direct canopy byte.
    pub direct_canopy: u8,
    /// The industrial byte.
    pub industrial: u8,
    /// The historic byte.
    pub historic: u8,
    /// The over-water share of a deck.
    pub bridge: u8,
    /// Climb from a to b.
    pub ascent: u8,
    /// Drop from a to b.
    pub descent: u8,
    /// The durable source id.
    pub source_id: u32,
    /// The ordinal within the source.
    pub ordinal: u8,
}

impl Default for EdgeSpec {
    fn default() -> Self {
        Self {
            a: 0,
            b: 0,
            kind: KIND_SIDEWALK,
            side: 0,
            length: 0.0,
            geometry: None,
            name_id: NAME_NONE,
            duration_seconds: 0,
            cover: 0,
            flags: 0,
            landmark: 0,
            art: 0,
            highway: 0,
            commercial: 0,
            direct_canopy: 0,
            industrial: 0,
            historic: 0,
            bridge: 0,
            ascent: 0,
            descent: 0,
            source_id: NO_SOURCE_ID,
            ordinal: 0,
        }
    }
}

impl EdgeSpec {
    /// A sidewalk from `a` to `b` of `length` meters.
    pub fn walk(a: u32, b: u32, length: f32) -> Self {
        Self {
            a,
            b,
            length,
            ..Self::default()
        }
    }
}

/// A transit line: colors, then name ids into the graph's names.
#[derive(Clone, Copy, Debug)]
pub struct RouteSpec {
    /// The livery.
    pub color: [u8; 3],
    /// The bullet's text color.
    pub text_color: [u8; 3],
    /// The bullet text's name id.
    pub short_name: u16,
    /// The long name's id.
    pub long_name: u16,
    /// The feed id's name id.
    pub id: u16,
}

/// A boarding edge's timetable lane, line and stop.
#[derive(Clone, Copy, Debug)]
pub struct BoardSpec {
    /// The board edge.
    pub edge: u32,
    /// The timetable lane.
    pub lane: u32,
    /// The line's index.
    pub route: u16,
    /// The stop along the lane.
    pub stop: u16,
}

/// A station door's street and side.
#[derive(Clone, Copy, Debug)]
pub struct DoorSpec {
    /// The access edge.
    pub edge: u32,
    /// The street's name id.
    pub street: u16,
    /// The side byte.
    pub side: u8,
}

/// A whole graph.
#[derive(Clone, Debug)]
pub struct GraphSpec {
    /// The origin's longitude.
    pub origin_lng: f64,
    /// The origin's latitude.
    pub origin_lat: f64,
    /// Degrees per quantized unit.
    pub scale: f64,
    /// The header's component count.
    pub component_count: u32,
    /// The nodes.
    pub nodes: Vec<NodeSpec>,
    /// The edges.
    pub edges: Vec<EdgeSpec>,
    /// The name table.
    pub names: Vec<String>,
    /// Each ferry's edge and pier name ids.
    pub ferry_endpoints: Vec<(u32, u16, u16)>,
    /// The transit lines.
    pub transit_routes: Vec<RouteSpec>,
    /// The boarding edges' lanes.
    pub board: Vec<BoardSpec>,
    /// Each ride edge and its line.
    pub ride: Vec<(u32, u16)>,
    /// The station doors.
    pub doors: Vec<DoorSpec>,
}

impl Default for GraphSpec {
    fn default() -> Self {
        Self {
            origin_lng: -74.0,
            origin_lat: 40.7,
            scale: 1e-6,
            component_count: 1,
            nodes: Vec::new(),
            edges: Vec::new(),
            names: Vec::new(),
            ferry_endpoints: Vec::new(),
            transit_routes: Vec::new(),
            board: Vec::new(),
            ride: Vec::new(),
            doors: Vec::new(),
        }
    }
}

fn column_tag(name: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

fn write_varint(out: &mut Vec<u8>, value: i32) {
    let mut rest = ((value << 1) ^ (value >> 31)) as u32;
    loop {
        let byte = (rest & 0x7f) as u8;
        rest >>= 7;
        if rest == 0 {
            out.push(byte);
            break;
        }
        out.push(byte | 0x80);
    }
}

fn le<T: Copy, const N: usize>(
    values: impl IntoIterator<Item = T>,
    bytes: fn(T) -> [u8; N],
) -> Vec<u8> {
    values.into_iter().flat_map(bytes).collect()
}

fn names_table(names: &[String]) -> Vec<u8> {
    let mut table = (names.len() as u32).to_le_bytes().to_vec();
    let mut cursor = 0u32;
    for name in names {
        table.extend(cursor.to_le_bytes());
        cursor += name.len() as u32;
    }
    table.extend(cursor.to_le_bytes());
    for name in names {
        table.extend(name.as_bytes());
    }
    table
}

fn transit_tables(spec: &GraphSpec) -> Vec<u8> {
    let mut table = (spec.transit_routes.len() as u32).to_le_bytes().to_vec();
    for route in &spec.transit_routes {
        table.extend(route.color);
        table.extend(route.text_color);
        table.extend(route.short_name.to_le_bytes());
        table.extend(route.long_name.to_le_bytes());
        table.extend(route.id.to_le_bytes());
    }
    table.extend((spec.board.len() as u32).to_le_bytes());
    for stop in &spec.board {
        table.extend(stop.edge.to_le_bytes());
        table.extend(stop.lane.to_le_bytes());
        table.extend(stop.route.to_le_bytes());
        table.extend(stop.stop.to_le_bytes());
    }
    table.extend((spec.ride.len() as u32).to_le_bytes());
    for &(edge, route) in &spec.ride {
        table.extend(edge.to_le_bytes());
        table.extend(route.to_le_bytes());
        table.extend([0, 0]);
    }
    table.extend((spec.doors.len() as u32).to_le_bytes());
    for door in &spec.doors {
        table.extend(door.edge.to_le_bytes());
        table.extend(door.street.to_le_bytes());
        table.extend([door.side, 0]);
    }
    table
}

/// The graph's file bytes.
pub fn encode(spec: &GraphSpec) -> Vec<u8> {
    let (nodes, edges) = (&spec.nodes, &spec.edges);
    let mut incident: Vec<Vec<u32>> = vec![Vec::new(); nodes.len()];
    for (edge, edge_spec) in edges.iter().enumerate() {
        incident[edge_spec.a as usize].push(edge as u32);
        incident[edge_spec.b as usize].push(edge as u32);
    }
    let mut csr = Vec::with_capacity(nodes.len() + 1);
    let mut adjacency = Vec::with_capacity(2 * edges.len());
    for list in &incident {
        csr.push(adjacency.len() as u32);
        adjacency.extend(list);
    }
    csr.push(adjacency.len() as u32);

    let kind_side: Vec<u8> = edges
        .iter()
        .map(|edge| (edge.kind & KIND_MASK) | (edge.side << SIDE_SHIFT))
        .collect();
    let mid_roadway: Vec<u8> = (0..nodes.len())
        .map(|node| {
            let mut walking = 0;
            let mut all_crossings = true;
            for &edge in &adjacency[csr[node] as usize..csr[node + 1] as usize] {
                let kind = kind_side[edge as usize] & KIND_MASK;
                if matches!(kind, KIND_ACCESS | KIND_BOARD | KIND_RIDE) {
                    continue;
                }
                walking += 1;
                if kind != KIND_CROSSING {
                    all_crossings = false;
                    break;
                }
            }
            u8::from(all_crossings && walking > 0)
        })
        .collect();

    let mut geometry = Vec::new();
    let mut offsets = Vec::with_capacity(edges.len());
    let mut counts = Vec::with_capacity(edges.len());
    for edge in edges {
        match &edge.geometry {
            None => {
                offsets.push(NO_GEOMETRY);
                counts.push(0u16);
            }
            Some(vertices) => {
                offsets.push(geometry.len() as u32);
                counts.push(vertices.len() as u16);
                let (mut previous_x, mut previous_y) = (0, 0);
                for &(vertex_x, vertex_y) in vertices {
                    write_varint(&mut geometry, vertex_x - previous_x);
                    write_varint(&mut geometry, vertex_y - previous_y);
                    (previous_x, previous_y) = (vertex_x, vertex_y);
                }
            }
        }
    }

    let edges_of = |wanted: &[u8]| -> Vec<u8> {
        le(
            edges
                .iter()
                .enumerate()
                .filter(|(_, edge)| wanted.contains(&(edge.kind & KIND_MASK)))
                .map(|(index, _)| index as u32),
            u32::to_le_bytes,
        )
    };
    let byte_column = |read: fn(&EdgeSpec) -> u8| -> Vec<u8> { edges.iter().map(read).collect() };
    let mut ferry_endpoints = (spec.ferry_endpoints.len() as u32).to_le_bytes().to_vec();
    for &(edge, a, b) in &spec.ferry_endpoints {
        ferry_endpoints.extend(edge.to_le_bytes());
        ferry_endpoints.extend(a.to_le_bytes());
        ferry_endpoints.extend(b.to_le_bytes());
    }

    let payloads: Vec<Vec<u8>> = vec![
        le(nodes.iter().map(|node| node.qx), i32::to_le_bytes),
        le(nodes.iter().map(|node| node.qy), i32::to_le_bytes),
        le(nodes.iter().map(|node| node.component), u16::to_le_bytes),
        mid_roadway,
        le(csr.iter().copied(), u32::to_le_bytes),
        le(adjacency.iter().copied(), u32::to_le_bytes),
        le(edges.iter().map(|edge| edge.a), u32::to_le_bytes),
        le(edges.iter().map(|edge| edge.b), u32::to_le_bytes),
        le(edges.iter().map(|edge| edge.length), f32::to_le_bytes),
        le(offsets, u32::to_le_bytes),
        le(counts, u16::to_le_bytes),
        le(edges.iter().map(|edge| edge.name_id), u16::to_le_bytes),
        le(
            edges.iter().map(|edge| edge.duration_seconds),
            u16::to_le_bytes,
        ),
        kind_side,
        byte_column(|edge| edge.flags),
        byte_column(|edge| edge.cover),
        byte_column(|edge| edge.landmark),
        byte_column(|edge| edge.art),
        byte_column(|edge| edge.highway),
        byte_column(|edge| edge.commercial),
        byte_column(|edge| edge.direct_canopy),
        byte_column(|edge| edge.industrial),
        byte_column(|edge| edge.historic),
        byte_column(|edge| edge.bridge),
        byte_column(|edge| edge.ascent),
        byte_column(|edge| edge.descent),
        le(edges.iter().map(|edge| edge.source_id), u32::to_le_bytes),
        byte_column(|edge| edge.ordinal),
        edges_of(&[KIND_FERRY]),
        edges_of(&[KIND_ACCESS, KIND_BOARD, KIND_RIDE]),
        edges_of(&[KIND_BOARD]),
        names_table(&spec.names),
        geometry,
        ferry_endpoints,
        transit_tables(spec),
    ];

    let mut body = Vec::new();
    let mut directory = Vec::with_capacity(SECTIONS.len());
    for (section, payload) in SECTIONS.iter().zip(&payloads) {
        while !(HEADER_BYTES + body.len()).is_multiple_of(SECTION_ALIGN) {
            body.push(0);
        }
        directory.push((
            HEADER_BYTES + body.len(),
            payload.len(),
            column_tag(section),
        ));
        body.extend(payload);
    }

    let mut bytes = vec![0u8; HEADER_BYTES];
    bytes[0..4].copy_from_slice(b"GRPH");
    bytes[4..6].copy_from_slice(&(FORMAT_VERSION as u16).to_le_bytes());
    bytes[6..8].copy_from_slice(&(HEADER_BYTES as u16).to_le_bytes());
    bytes[8..12].copy_from_slice(&(nodes.len() as u32).to_le_bytes());
    bytes[12..16].copy_from_slice(&(edges.len() as u32).to_le_bytes());
    bytes[16..24].copy_from_slice(&spec.origin_lng.to_le_bytes());
    bytes[24..32].copy_from_slice(&spec.origin_lat.to_le_bytes());
    bytes[32..40].copy_from_slice(&spec.scale.to_le_bytes());
    bytes[40..44].copy_from_slice(&spec.component_count.to_le_bytes());
    bytes[44..48].copy_from_slice(&(directory.len() as u32).to_le_bytes());
    let greatest = |read: fn(&EdgeSpec) -> u8| edges.iter().map(read).max().unwrap_or(0);
    let maxima = [
        greatest(|edge| edge.cover),
        greatest(|edge| edge.landmark),
        greatest(|edge| edge.art),
        greatest(|edge| edge.commercial),
        greatest(|edge| edge.direct_canopy),
        greatest(|edge| edge.industrial),
        greatest(|edge| edge.historic),
        greatest(|edge| edge.bridge),
    ];
    bytes[48..56].copy_from_slice(&maxima);
    let relief = edges
        .iter()
        .map(|edge| u16::from(edge.ascent) + u16::from(edge.descent))
        .max()
        .unwrap_or(0);
    bytes[56..58].copy_from_slice(&relief.to_le_bytes());
    bytes[58] = u8::from(edges.iter().any(|edge| edge.flags & TUNNEL_FLAG != 0));
    for (index, (offset, length, tag)) in directory.into_iter().enumerate() {
        let at = DIRECTORY_AT + DIRECTORY_ENTRY_BYTES * index;
        bytes[at..at + 4].copy_from_slice(&(offset as u32).to_le_bytes());
        bytes[at + 4..at + 8].copy_from_slice(&(length as u32).to_le_bytes());
        bytes[at + 8..at + 12].copy_from_slice(&tag.to_le_bytes());
    }
    bytes.extend(body);
    bytes
}

/// The graph, decoded by the core.
pub fn build(spec: &GraphSpec) -> Graph {
    Graph::decode(
        encode(spec),
        GraphIdentity {
            hash: String::new(),
            key_hash: String::new(),
        },
    )
    .expect("the builder writes a graph the core reads")
}
