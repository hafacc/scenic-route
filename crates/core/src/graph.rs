//! The routing graph (GRPH v13), read in place from the file's bytes; a port of web/src/routing/graph.ts.

use std::collections::HashMap;

use crate::bytes::{Column, Reader, Scalar};
use crate::error::{DecodeError, check_version};
use crate::walk;

/// The GRPH version this core reads.
pub const FORMAT_VERSION: u32 = 13;
const MAGIC: &str = "GRPH";
const HEADER_BYTES: usize = 640;
const DIRECTORY_AT: usize = 64;
const DIRECTORY_ENTRY_BYTES: usize = 12;
const HAS_TUNNELS_FLAG: u8 = 0x1;

const KIND_MASK: u8 = 0x7;
const KIND_ACCESS: u8 = 5;
const KIND_RIDE: u8 = 7;
const NAME_NONE: u16 = 0xffff;
const GEOMETRY_RIGHT_FLAG: u8 = 0x4;
// Mirrors crates/tiler/src/graph.rs; the only trace of the feed's surface flag left in the graph.
const SURFACE_ACCESS_SECONDS: f64 = 30.0;
const UNDERGROUND_ACCESS_SECONDS: f64 = 90.0;

/// An edge flag: the walk runs underground.
pub const TUNNEL_FLAG: u8 = 0x10;
/// An access edge's door bit: a way out only.
pub const EXIT_ONLY_FLAG: u8 = 0x20;
/// An access edge's door bit: a way in only.
pub const ENTRY_ONLY_FLAG: u8 = 0x40;
/// An access edge's door bit: the door is a lift.
pub const ELEVATOR_FLAG: u8 = 0x80;
/// A ride's only flag, borrowing the entry-only bit: staying aboard between two boardings.
pub const STAY_ABOARD_FLAG: u8 = 0x40;
/// An access edge between two stations of a complex, borrowing the steps bit.
pub const TRANSFER_FLAG: u8 = 0x2;

/// No durable identity: a crossing, link or ferry.
pub const NO_SOURCE_ID: u32 = 0xffff_ffff;
const DURABLE_SIDE_STRIDE: u64 = 256;
const DURABLE_SOURCE_STRIDE: u64 = 2048;
const SIDE_SHIFT: u8 = 3;
const SIDE_MASK: u8 = 0x7;
const NO_GEOMETRY: u32 = 0xffff_ffff;

/// What an edge is; the low three bits of its kind+side byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeKind {
    /// One side of a street.
    Sidewalk,
    /// A walk across a roadway.
    Crossing,
    /// A short join between two walking edges.
    Link,
    /// A footpath with no street.
    Path,
    /// A boat between two piers.
    Ferry,
    /// A walk into, out of or between stations.
    Access,
    /// Getting on a train: the platform wait.
    Board,
    /// A train between two stops.
    Ride,
}

impl EdgeKind {
    fn from_byte(kind_side: u8) -> Self {
        match kind_side & KIND_MASK {
            0 => Self::Sidewalk,
            1 => Self::Crossing,
            2 => Self::Link,
            3 => Self::Path,
            4 => Self::Ferry,
            5 => Self::Access,
            6 => Self::Board,
            _ => Self::Ride,
        }
    }

    /// Whether this is one of the three directed station kinds.
    pub fn is_transit(self) -> bool {
        matches!(self, Self::Access | Self::Board | Self::Ride)
    }
}

/// A graph's two FNV-1a 64 hashes, from `routing/<city>.version.json`; a file can't hold its own.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GraphIdentity {
    /// Changes on any rebuild at all.
    pub hash: String,
    /// The hash of the durable key space, which the shed file is placed against.
    pub key_hash: String,
}

/// Where a board edge's train runs: the timetable lane, the route and the stop along it.
#[derive(Clone, Copy, Debug)]
struct BoardRecord {
    lane: u32,
    stop: u16,
}

/// Which side of its street a sidewalk runs on, as stored (not flipped by travel).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Side {
    /// The north side.
    North,
    /// The east side.
    East,
    /// The south side.
    South,
    /// The west side.
    West,
}

impl Side {
    fn from_bits(bits: u8) -> Option<Self> {
        match bits & SIDE_MASK {
            1 => Some(Self::North),
            2 => Some(Self::East),
            3 => Some(Self::South),
            4 => Some(Self::West),
            _ => None,
        }
    }

    /// The side's word: "north", "east", "south" or "west".
    pub fn word(self) -> &'static str {
        match self {
            Self::North => "north",
            Self::East => "east",
            Self::South => "south",
            Self::West => "west",
        }
    }
}

/// A transit line, as the graph's side table carries it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransitRoute {
    /// The bullet's text, such as "A".
    pub short_name: String,
    /// The line's full name.
    pub long_name: String,
    /// The feed's route id, which the display artifact joins on.
    pub id: String,
    /// The livery, as "#rrggbb".
    pub color: String,
    /// The bullet's text color, as "#rrggbb".
    pub text_color: String,
}

/// The street a station door opens onto, named by its own curb.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DoorStreet {
    /// The raw street name.
    pub street: String,
    /// The side of it the door is on.
    pub side: Option<Side>,
}

/// The transit side tables: lines, boardings, rides and doors.
#[derive(Default)]
struct TransitTables {
    routes: Vec<TransitRoute>,
    boards: HashMap<u32, BoardRecord>,
    route_of: HashMap<u32, usize>,
    doors: HashMap<u32, DoorStreet>,
}

/// A decoded routing graph that owns its bytes and reads the columns in place.
pub struct Graph {
    bytes: Vec<u8>,
    identity: GraphIdentity,
    node_count: usize,
    edge_count: usize,
    origin_lng: f64,
    origin_lat: f64,
    scale: f64,
    node_qx: Column<i32>,
    node_qy: Column<i32>,
    node_component: Column<u16>,
    node_mid_roadway: Column<u8>,
    csr: Column<u32>,
    adjacency: Column<u32>,
    edge_node_a: Column<u32>,
    edge_node_b: Column<u32>,
    edge_length: Column<f32>,
    edge_geom_offset: Column<u32>,
    edge_geom_count: Column<u16>,
    edge_name_id: Column<u16>,
    edge_duration_seconds: Column<u16>,
    edge_kind_side: Column<u8>,
    edge_flags: Column<u8>,
    edge_cover: Column<u8>,
    edge_landmark: Column<u8>,
    edge_art: Column<u8>,
    edge_highway: Column<u8>,
    edge_commercial: Column<u8>,
    edge_direct_canopy: Column<u8>,
    edge_industrial: Column<u8>,
    edge_historic: Column<u8>,
    edge_bridge: Column<u8>,
    edge_ascent: Column<u8>,
    edge_descent: Column<u8>,
    edge_source_id: Column<u32>,
    edge_ordinal: Column<u8>,
    geometry_offset: usize,
    geometry_length: usize,
    ferry_edges: Vec<u32>,
    transit_edges: Vec<u32>,
    board_edges: Vec<u32>,
    max_cover: f64,
    max_landmark: f64,
    max_art: f64,
    max_commercial: f64,
    max_direct_canopy: f64,
    max_historic: f64,
    max_bridge: f64,
    max_industrial: f64,
    max_relief: f64,
    has_tunnels: bool,
    min_ride_sec_per_meter: f64,
    min_access_sec_per_meter: f64,
    ferry_endpoint_names: HashMap<u32, (String, String)>,
    names: Vec<String>,
    transit: TransitTables,
    node_platform: Vec<bool>,
    walk: walk::WalkSeconds,
}

/// FNV-1a 32 over a section's name, which its directory entry carries as a check.
fn column_tag(name: &str) -> u32 {
    let mut hash: u32 = 0x811c_9dc5;
    for byte in name.bytes() {
        hash ^= u32::from(byte);
        hash = hash.wrapping_mul(0x0100_0193);
    }
    hash
}

/// Walks the section directory in order, checking each entry's tag.
struct Sections<'a> {
    reader: Reader<'a>,
    count: usize,
    next: usize,
}

impl Sections<'_> {
    /// The next section's offset and length; offset 0 is a section the file doesn't carry.
    fn next(&mut self, name: &str) -> Result<(usize, usize), DecodeError> {
        let index = self.next;
        self.next += 1;
        if index >= self.count {
            return Ok((0, 0));
        }
        let at = DIRECTORY_AT + DIRECTORY_ENTRY_BYTES * index;
        let offset = self.reader.usize(at)?;
        let length = self.reader.usize(at + 4)?;
        if offset != 0 {
            if self.reader.u32(at + 8)? != column_tag(name) {
                return Err(DecodeError::Invalid(format!(
                    "section {index} of this graph is not {name}"
                )));
            }
            self.reader.slice(offset, length)?;
        }
        Ok((offset, length))
    }
}

impl Graph {
    /// Decodes a GRPH file, refusing any version but this core's rather than misreading it.
    pub fn decode(bytes: Vec<u8>, identity: GraphIdentity) -> Result<Self, DecodeError> {
        let reader = Reader::new(&bytes, "routing graph");
        reader.magic(0, MAGIC)?;
        check_version("routing graph", u32::from(reader.u16(4)?), FORMAT_VERSION)?;
        if usize::from(reader.u16(6)?) != HEADER_BYTES {
            return Err(DecodeError::Invalid(format!(
                "a v{FORMAT_VERSION} routing graph's header is {HEADER_BYTES} bytes"
            )));
        }
        let node_count = reader.usize(8)?;
        let edge_count = reader.usize(12)?;
        let origin_lng = reader.f64(16)?;
        let origin_lat = reader.f64(24)?;
        let scale = reader.f64(32)?;
        let mut sections = Sections {
            reader,
            count: reader.usize(44)?,
            next: 0,
        };

        // A section the file doesn't carry reads as zeros, appended to the bytes so every read stays in place.
        let mut appended = 0;
        let mut column = |name: &str, count: usize, size: usize| -> Result<Pending, DecodeError> {
            let (offset, length) = sections.next(name)?;
            if offset == 0 {
                appended += count * size;
                Ok(Pending {
                    offset: None,
                    count,
                })
            } else if length != count * size {
                Err(DecodeError::Invalid(format!(
                    "{name}: {length} bytes is not {count} elements"
                )))
            } else {
                Ok(Pending {
                    offset: Some(offset),
                    count,
                })
            }
        };
        let node_qx = column("nodeQx", node_count, 4)?;
        let node_qy = column("nodeQy", node_count, 4)?;
        let node_component = column("nodeComponent", node_count, 2)?;
        let node_mid_roadway = column("nodeMidRoadway", node_count, 1)?;
        let csr = column("csr", node_count + 1, 4)?;
        let adjacency = column("adjacency", 2 * edge_count, 4)?;
        let edge_node_a = column("edgeNodeA", edge_count, 4)?;
        let edge_node_b = column("edgeNodeB", edge_count, 4)?;
        let edge_length = column("edgeLength", edge_count, 4)?;
        let edge_geom_offset = column("edgeGeomOffset", edge_count, 4)?;
        let edge_geom_count = column("edgeGeomCount", edge_count, 2)?;
        let edge_name_id = column("edgeNameId", edge_count, 2)?;
        let edge_duration_seconds = column("edgeDurationSeconds", edge_count, 2)?;
        let edge_kind_side = column("edgeKindSide", edge_count, 1)?;
        let edge_flags = column("edgeFlags", edge_count, 1)?;
        let edge_cover = column("edgeCover", edge_count, 1)?;
        let edge_landmark = column("edgeLandmark", edge_count, 1)?;
        let edge_art = column("edgeArt", edge_count, 1)?;
        let edge_highway = column("edgeHighway", edge_count, 1)?;
        let edge_commercial = column("edgeCommercial", edge_count, 1)?;
        let edge_direct_canopy = column("edgeDirectCanopy", edge_count, 1)?;
        let edge_industrial = column("edgeIndustrial", edge_count, 1)?;
        let edge_historic = column("edgeHistoric", edge_count, 1)?;
        let edge_bridge = column("edgeBridge", edge_count, 1)?;
        let edge_ascent = column("edgeAscent", edge_count, 1)?;
        let edge_descent = column("edgeDescent", edge_count, 1)?;
        let edge_source_id = column("edgeSourceId", edge_count, 4)?;
        let edge_ordinal = column("edgeOrdinal", edge_count, 1)?;
        let ferry_edges = id_list(&reader, sections.next("ferryEdges")?, "ferryEdges")?;
        let transit_edges = id_list(&reader, sections.next("transitEdges")?, "transitEdges")?;
        let board_edges = id_list(&reader, sections.next("boardEdges")?, "boardEdges")?;
        let (names_offset, _) = sections.next("names")?;
        let (geometry_offset, geometry_length) = sections.next("geometry")?;
        let (ferry_table, _) = sections.next("ferryEndpoints")?;
        let (transit_table, transit_bytes) = sections.next("transitTables")?;

        let max_cover = f64::from(reader.u8(48)?) / 255.0;
        let max_landmark = f64::from(reader.u8(49)?) / 255.0;
        let max_art = f64::from(reader.u8(50)?) / 255.0;
        let max_commercial = f64::from(reader.u8(51)?) / 255.0;
        let max_direct_canopy = f64::from(reader.u8(52)?) / 255.0;
        let max_historic = f64::from(reader.u8(54)?) / 255.0;
        let max_bridge = f64::from(reader.u8(55)?) / 255.0;
        let max_industrial = f64::from(reader.u8(53)?) / 255.0;
        let max_relief = f64::from(reader.u16(56)?) / 255.0;
        let has_tunnels = reader.u8(58)? & HAS_TUNNELS_FLAG != 0;

        let names = if names_offset == 0 {
            Vec::new()
        } else {
            reader.string_table(names_offset)?
        };
        let ferry_endpoint_names = decode_ferry_endpoints(&reader, ferry_table, &names)?;
        let transit = decode_transit_tables(&reader, transit_table, transit_bytes, &names)?;

        let mut bytes = bytes;
        // One growth, not a doubling per section: a city's graph is tens of megabytes.
        bytes.reserve_exact(appended);
        let mut graph = Self {
            identity,
            node_count,
            edge_count,
            origin_lng,
            origin_lat,
            scale,
            node_qx: make(node_qx, &mut bytes),
            node_qy: make(node_qy, &mut bytes),
            node_component: make(node_component, &mut bytes),
            node_mid_roadway: make(node_mid_roadway, &mut bytes),
            csr: make(csr, &mut bytes),
            adjacency: make(adjacency, &mut bytes),
            edge_node_a: make(edge_node_a, &mut bytes),
            edge_node_b: make(edge_node_b, &mut bytes),
            edge_length: make(edge_length, &mut bytes),
            edge_geom_offset: make(edge_geom_offset, &mut bytes),
            edge_geom_count: make(edge_geom_count, &mut bytes),
            edge_name_id: make(edge_name_id, &mut bytes),
            edge_duration_seconds: make(edge_duration_seconds, &mut bytes),
            edge_kind_side: make(edge_kind_side, &mut bytes),
            edge_flags: make(edge_flags, &mut bytes),
            edge_cover: make(edge_cover, &mut bytes),
            edge_landmark: make(edge_landmark, &mut bytes),
            edge_art: make(edge_art, &mut bytes),
            edge_highway: make(edge_highway, &mut bytes),
            edge_commercial: make(edge_commercial, &mut bytes),
            edge_direct_canopy: make(edge_direct_canopy, &mut bytes),
            edge_industrial: make(edge_industrial, &mut bytes),
            edge_historic: make(edge_historic, &mut bytes),
            edge_bridge: make(edge_bridge, &mut bytes),
            edge_ascent: make(edge_ascent, &mut bytes),
            edge_descent: make(edge_descent, &mut bytes),
            edge_source_id: make(edge_source_id, &mut bytes),
            edge_ordinal: make(edge_ordinal, &mut bytes),
            geometry_offset,
            geometry_length,
            ferry_edges,
            transit_edges,
            board_edges,
            max_cover,
            max_landmark,
            max_art,
            max_commercial,
            max_direct_canopy,
            max_historic,
            max_bridge,
            max_industrial,
            max_relief,
            has_tunnels,
            min_ride_sec_per_meter: f64::INFINITY,
            min_access_sec_per_meter: f64::INFINITY,
            ferry_endpoint_names,
            names,
            transit,
            node_platform: Vec::new(),
            walk: walk::WalkSeconds::default(),
            bytes,
        };
        graph.check_topology()?;
        graph.derive();
        Ok(graph)
    }

    /// Every node and edge id a search follows stays inside the graph, so a bad file can't index out.
    fn check_topology(&self) -> Result<(), DecodeError> {
        let adjacency_length = self.adjacency.len();
        let mut previous = 0;
        for node in 0..=self.node_count {
            let slot = self.csr.get(&self.bytes, node) as usize;
            if slot < previous || slot > adjacency_length {
                return Err(DecodeError::Invalid(format!("csr[{node}] is out of order")));
            }
            previous = slot;
        }
        for slot in 0..adjacency_length {
            if self.adjacency.get(&self.bytes, slot) as usize >= self.edge_count {
                return Err(DecodeError::Invalid(format!(
                    "adjacency[{slot}] names no edge"
                )));
            }
        }
        for edge in 0..self.edge_count {
            if self.node_a(edge) >= self.node_count || self.node_b(edge) >= self.node_count {
                return Err(DecodeError::Invalid(format!("edge {edge} names no node")));
            }
        }
        for list in [&self.ferry_edges, &self.transit_edges, &self.board_edges] {
            if list.iter().any(|&edge| edge as usize >= self.edge_count) {
                return Err(DecodeError::Invalid(
                    "an edge list names no edge".to_owned(),
                ));
            }
        }
        Ok(())
    }

    /// Figures the TS derives at decode, and the walk seconds its engine bakes on load.
    fn derive(&mut self) {
        for &edge in &self.transit_edges {
            let edge = edge as usize;
            let length = self.length(edge);
            if length <= 0.0 {
                continue;
            }
            let per_meter = self.duration_seconds(edge) / length;
            match self.kind_side(edge) & KIND_MASK {
                KIND_RIDE => {
                    self.min_ride_sec_per_meter = self.min_ride_sec_per_meter.min(per_meter)
                }
                KIND_ACCESS => {
                    self.min_access_sec_per_meter = self.min_access_sec_per_meter.min(per_meter)
                }
                _ => {}
            }
        }
        let mut platform = vec![false; self.node_count];
        for &edge in &self.board_edges {
            platform[self.node_b(edge as usize)] = true;
        }
        for &edge in &self.transit_edges {
            let edge = edge as usize;
            if self.kind_side(edge) & KIND_MASK == KIND_RIDE {
                platform[self.node_a(edge)] = true;
                platform[self.node_b(edge)] = true;
            }
        }
        self.node_platform = platform;
        self.walk = walk::WalkSeconds::bake(self);
    }

    /// The graph's identity hashes.
    pub fn identity(&self) -> &GraphIdentity {
        &self.identity
    }

    /// How many nodes.
    pub fn node_count(&self) -> usize {
        self.node_count
    }

    /// How many edges.
    pub fn edge_count(&self) -> usize {
        self.edge_count
    }

    /// A node's latitude.
    #[inline]
    pub fn node_lat(&self, node: usize) -> f64 {
        self.origin_lat + f64::from(self.node_qy.get(&self.bytes, node)) * self.scale
    }

    /// A node's longitude.
    #[inline]
    pub fn node_lng(&self, node: usize) -> f64 {
        self.origin_lng + f64::from(self.node_qx.get(&self.bytes, node)) * self.scale
    }

    /// The connected component a node belongs to.
    pub fn node_component(&self, node: usize) -> u16 {
        self.node_component.get(&self.bytes, node)
    }

    /// Whether a node is a joint inside one divided-street crossing.
    #[inline]
    pub fn node_mid_roadway(&self, node: usize) -> bool {
        self.node_mid_roadway.get(&self.bytes, node) != 0
    }

    /// Whether a node stands on a platform, which tells an alight from a station's way out.
    #[inline]
    pub fn node_platform(&self, node: usize) -> bool {
        self.node_platform[node]
    }

    /// The edges touching a node, in the file's order.
    #[inline]
    pub fn neighbors(&self, node: usize) -> impl Iterator<Item = usize> + '_ {
        let from = self.csr.get(&self.bytes, node) as usize;
        let to = self.csr.get(&self.bytes, node + 1) as usize;
        (from..to).map(move |slot| self.adjacency.get(&self.bytes, slot) as usize)
    }

    /// An edge's stored first node.
    #[inline]
    pub fn node_a(&self, edge: usize) -> usize {
        self.edge_node_a.get(&self.bytes, edge) as usize
    }

    /// An edge's stored second node.
    #[inline]
    pub fn node_b(&self, edge: usize) -> usize {
        self.edge_node_b.get(&self.bytes, edge) as usize
    }

    /// The node at an edge's far end from `node`.
    #[inline]
    pub fn other_end(&self, edge: usize, node: usize) -> usize {
        let node_a = self.node_a(edge);
        if node_a == node {
            self.node_b(edge)
        } else {
            node_a
        }
    }

    /// An edge's geodesic length in meters, widened from the file's f32.
    #[inline]
    pub fn length(&self, edge: usize) -> f64 {
        f64::from(self.edge_length.get(&self.bytes, edge))
    }

    /// A ferry's baked crossing-plus-average-wait, or a transit edge's seconds; 0 for walking kinds.
    #[inline]
    pub fn duration_seconds(&self, edge: usize) -> f64 {
        f64::from(self.edge_duration_seconds.get(&self.bytes, edge))
    }

    #[inline]
    fn kind_side(&self, edge: usize) -> u8 {
        self.edge_kind_side.get(&self.bytes, edge)
    }

    /// What an edge is.
    #[inline]
    pub fn kind(&self, edge: usize) -> EdgeKind {
        EdgeKind::from_byte(self.kind_side(edge))
    }

    /// An edge's flag byte.
    #[inline]
    pub fn flags(&self, edge: usize) -> u8 {
        self.edge_flags.get(&self.bytes, edge)
    }

    /// Whether an edge runs underground.
    #[inline]
    pub fn is_tunnel(&self, edge: usize) -> bool {
        self.flags(edge) & TUNNEL_FLAG != 0
    }

    /// Whether any edge runs underground, which lets the shelter bound meet a tunnel.
    pub fn has_tunnels(&self) -> bool {
        self.has_tunnels
    }

    /// The tree cover byte, 0..254.
    #[inline]
    pub fn cover(&self, edge: usize) -> u8 {
        self.edge_cover.get(&self.bytes, edge)
    }

    /// The landmark byte.
    #[inline]
    pub fn landmark(&self, edge: usize) -> u8 {
        self.edge_landmark.get(&self.bytes, edge)
    }

    /// The public-art byte.
    #[inline]
    pub fn art(&self, edge: usize) -> u8 {
        self.edge_art.get(&self.bytes, edge)
    }

    /// The road and rail nuisance byte.
    #[inline]
    pub fn highway(&self, edge: usize) -> u8 {
        self.edge_highway.get(&self.bytes, edge)
    }

    /// The nice-commercial-frontage byte.
    #[inline]
    pub fn commercial(&self, edge: usize) -> u8 {
        self.edge_commercial.get(&self.bytes, edge)
    }

    /// The unblurred canopy-overhead byte.
    #[inline]
    pub fn direct_canopy(&self, edge: usize) -> u8 {
        self.edge_direct_canopy.get(&self.bytes, edge)
    }

    /// The industrial-frontage byte.
    #[inline]
    pub fn industrial(&self, edge: usize) -> u8 {
        self.edge_industrial.get(&self.bytes, edge)
    }

    /// The historic-district byte.
    #[inline]
    pub fn historic(&self, edge: usize) -> u8 {
        self.edge_historic.get(&self.bytes, edge)
    }

    /// The over-water bridge byte.
    #[inline]
    pub fn bridge(&self, edge: usize) -> u8 {
        self.edge_bridge.get(&self.bytes, edge)
    }

    /// The grade climbed walking a to b, as a byte of 35%.
    #[inline]
    pub fn ascent(&self, edge: usize) -> u8 {
        self.edge_ascent.get(&self.bytes, edge)
    }

    /// The grade dropped walking a to b, as a byte of 35%.
    #[inline]
    pub fn descent(&self, edge: usize) -> u8 {
        self.edge_descent.get(&self.bytes, edge)
    }

    /// The edge's source record id, `0xffffffff` for a crossing, link or ferry; every side
    /// offset from one street shares it.
    #[inline]
    pub fn source_id(&self, edge: usize) -> u32 {
        self.edge_source_id.get(&self.bytes, edge)
    }

    /// The key that survives a rebuild, or None for an edge with no durable identity.
    pub fn durable_key(&self, edge: usize) -> Option<u64> {
        let source_id = self.edge_source_id.get(&self.bytes, edge);
        if source_id == NO_SOURCE_ID {
            None
        } else {
            let side = (self.kind_side(edge) >> SIDE_SHIFT) & SIDE_MASK;
            Some(durable_key(
                source_id,
                side,
                self.edge_ordinal.get(&self.bytes, edge),
            ))
        }
    }

    /// The ferry edges.
    pub fn ferry_edges(&self) -> &[u32] {
        &self.ferry_edges
    }

    /// Every access, board and ride edge.
    pub fn transit_edges(&self) -> &[u32] {
        &self.transit_edges
    }

    /// The board edges.
    pub fn board_edges(&self) -> &[u32] {
        &self.board_edges
    }

    /// The greatest cover byte over 255.
    pub fn max_cover(&self) -> f64 {
        self.max_cover
    }

    /// The greatest landmark byte over 255.
    pub fn max_landmark(&self) -> f64 {
        self.max_landmark
    }

    /// The greatest art byte over 255.
    pub fn max_art(&self) -> f64 {
        self.max_art
    }

    /// The greatest commercial byte over 255.
    pub fn max_commercial(&self) -> f64 {
        self.max_commercial
    }

    /// The greatest direct canopy byte over 255.
    pub fn max_direct_canopy(&self) -> f64 {
        self.max_direct_canopy
    }

    /// The greatest historic byte over 255.
    pub fn max_historic(&self) -> f64 {
        self.max_historic
    }

    /// The greatest bridge byte over 255.
    pub fn max_bridge(&self) -> f64 {
        self.max_bridge
    }

    /// The greatest industrial frontage byte over 255.
    pub fn max_industrial(&self) -> f64 {
        self.max_industrial
    }

    /// The greatest relief the header bakes, over 255; zero where the region has no elevation.
    pub fn max_relief(&self) -> f64 {
        self.max_relief
    }

    /// The least seconds per meter over ride edges; infinite with no rail.
    pub fn min_ride_sec_per_meter(&self) -> f64 {
        self.min_ride_sec_per_meter
    }

    /// The least seconds per meter over access edges; infinite with no rail.
    pub fn min_access_sec_per_meter(&self) -> f64 {
        self.min_access_sec_per_meter
    }

    /// The two pier names of a ferry edge, aligned to its nodes a and b.
    pub fn ferry_endpoint_names(&self, edge: usize) -> Option<&(String, String)> {
        self.ferry_endpoint_names.get(&(edge as u32))
    }

    /// A board edge's timetable lane, hashed by the ingest so graph and timetable agree.
    pub fn lane_of(&self, edge: usize) -> Option<u32> {
        self.transit
            .boards
            .get(&(edge as u32))
            .map(|record| record.lane)
    }

    /// A board edge's stop index along its lane, as the feed counts them.
    pub fn stop_index_of(&self, edge: usize) -> Option<usize> {
        self.transit
            .boards
            .get(&(edge as u32))
            .map(|record| usize::from(record.stop))
    }

    /// Seconds to walk an edge whole, in its stored direction or against it.
    #[inline]
    pub fn walk_seconds(&self, edge: usize, forward: bool) -> f64 {
        self.walk.seconds(edge, forward)
    }

    /// The fastest walking speed any edge allows, as a multiple of the flat speed.
    pub fn max_speed_factor(&self) -> f64 {
        self.walk.max_speed_factor
    }

    /// An edge's polyline, as (longitudes, latitudes); a no-geometry edge is the line between its nodes.
    pub fn edge_path(&self, edge: usize) -> (Vec<f64>, Vec<f64>) {
        let offset = self.edge_geom_offset.get(&self.bytes, edge);
        // Under two stored points is no line, so it draws as its two nodes like an edge with none.
        if offset == NO_GEOMETRY || self.edge_geom_count.get(&self.bytes, edge) < 2 {
            let (node_a, node_b) = (self.node_a(edge), self.node_b(edge));
            (
                vec![self.node_lng(node_a), self.node_lng(node_b)],
                vec![self.node_lat(node_a), self.node_lat(node_b)],
            )
        } else {
            let count = usize::from(self.edge_geom_count.get(&self.bytes, edge));
            let mut lngs = Vec::with_capacity(count);
            let mut lats = Vec::with_capacity(count);
            self.for_each_quantized(edge, |quantized_x, quantized_y| {
                lngs.push(self.origin_lng + quantized_x as f64 * self.scale);
                lats.push(self.origin_lat + quantized_y as f64 * self.scale);
            });
            (lngs, lats)
        }
    }

    /// Visits an edge's stored vertices in quantized units; the first pair is absolute, the rest deltas.
    pub(crate) fn for_each_quantized(&self, edge: usize, mut visit: impl FnMut(i64, i64)) {
        let count = usize::from(self.edge_geom_count.get(&self.bytes, edge));
        let geometry = self
            .bytes
            .get(self.geometry_offset..self.geometry_offset + self.geometry_length)
            .unwrap_or_default();
        let mut cursor = self.edge_geom_offset.get(&self.bytes, edge) as usize;
        let mut quantized_x: i64 = 0;
        let mut quantized_y: i64 = 0;
        for _ in 0..count {
            quantized_x += i64::from(zigzag_varint(geometry, &mut cursor));
            quantized_y += i64::from(zigzag_varint(geometry, &mut cursor));
            visit(quantized_x, quantized_y);
        }
    }

    /// An edge's vertices in quantized units, as the web's tree cover reads them: its two nodes
    /// where it stores no geometry, else every stored vertex.
    pub(crate) fn quantized_vertices(&self, edge: usize, xs: &mut Vec<f64>, ys: &mut Vec<f64>) {
        xs.clear();
        ys.clear();
        if self.edge_geom_offset.get(&self.bytes, edge) == NO_GEOMETRY {
            for node in [self.node_a(edge), self.node_b(edge)] {
                xs.push(f64::from(self.node_qx.get(&self.bytes, node)));
                ys.push(f64::from(self.node_qy.get(&self.bytes, node)));
            }
        } else {
            self.for_each_quantized(edge, |quantized_x, quantized_y| {
                xs.push(quantized_x as f64);
                ys.push(quantized_y as f64);
            });
        }
    }

    /// The edge's raw street name, or None.
    pub fn name(&self, edge: usize) -> Option<&str> {
        let id = self.edge_name_id.get(&self.bytes, edge);
        if id == NAME_NONE {
            None
        } else {
            self.names.get(usize::from(id)).map(String::as_str)
        }
    }

    /// The stored side of a sidewalk; None for crossings, links and paths.
    pub fn side(&self, edge: usize) -> Option<Side> {
        Side::from_bits(self.kind_side(edge) >> SIDE_SHIFT)
    }

    /// Whether a sidewalk's geometry runs with the street on its right.
    pub fn geometry_right(&self, edge: usize) -> bool {
        self.flags(edge) & GEOMETRY_RIGHT_FLAG != 0
    }

    /// Whether this is a station platform node (a board's far end or either end of a ride).
    pub fn is_platform(&self, node: usize) -> bool {
        self.node_platform[node]
    }

    /// A board or ride edge's line; None for an access edge, which belongs to no one line.
    pub fn route_of(&self, edge: usize) -> Option<&TransitRoute> {
        self.transit
            .route_of
            .get(&(edge as u32))
            .and_then(|&index| self.transit.routes.get(index))
    }

    /// The street an access edge's door opens onto.
    pub fn door_street(&self, edge: usize) -> Option<&DoorStreet> {
        self.transit.doors.get(&(edge as u32))
    }

    fn has_flag(&self, edge: usize, kind: EdgeKind, flag: u8) -> bool {
        self.kind(edge) == kind && self.flags(edge) & flag != 0
    }

    /// The walk from one station of a complex to another's platforms.
    pub fn is_station_transfer(&self, edge: usize) -> bool {
        self.has_flag(edge, EdgeKind::Access, TRANSFER_FLAG)
    }

    /// Internal to one boarding: costs nothing, covers no ground and is no stop of the ride.
    pub fn is_stay_aboard(&self, edge: usize) -> bool {
        self.has_flag(edge, EdgeKind::Ride, STAY_ABOARD_FLAG)
    }

    /// Whether an access edge's door is a lift.
    pub fn is_elevator_door(&self, edge: usize) -> bool {
        self.has_flag(edge, EdgeKind::Access, ELEVATOR_FLAG)
    }

    /// Whether an access edge is a stop in the street rather than a station with a way in.
    pub fn is_surface_stop(&self, edge: usize) -> bool {
        let stair = self.duration_seconds(edge) - self.length(edge) / walk::WALK_METERS_PER_SECOND;
        stair < (SURFACE_ACCESS_SECONDS + UNDERGROUND_ACCESS_SECONDS) / 2.0
    }

    /// A station node's name, read off its named access edge; None off a station.
    pub fn station_name(&self, node: usize) -> Option<&str> {
        self.neighbors(node).find_map(|edge| {
            if self.kind(edge) == EdgeKind::Access
                && self.node_a(edge) == node
                && !self.is_station_transfer(edge)
            {
                self.name(edge)
            } else {
                None
            }
        })
    }

    // The alight hangs off the arrival node, never off the node a board lands on.
    fn platform_arrival(&self, boarding_node: usize) -> usize {
        self.neighbors(boarding_node)
            .find(|&edge| self.is_stay_aboard(edge) && self.node_b(edge) == boarding_node)
            .map_or(boarding_node, |edge| self.node_a(edge))
    }

    /// Where a train from this platform ends up: the station at the end of its ride chain.
    pub fn pattern_terminus(&self, platform_node: usize) -> Option<&str> {
        let mut node = platform_node;
        while let Some(edge) = self
            .neighbors(node)
            .find(|&edge| self.kind(edge) == EdgeKind::Ride && self.node_a(edge) == node)
        {
            node = self.node_b(edge);
        }
        let arrival = self.platform_arrival(node);
        let mut station = None;
        for edge in self.neighbors(arrival) {
            if self.kind(edge) == EdgeKind::Access && self.node_a(edge) == arrival {
                station = self.station_name(self.node_b(edge));
            }
        }
        station
    }

    /// The part of an edge's polyline between two distances along it, measured as `Snap::meters_from_a`.
    pub fn sub_edge_path(
        &self,
        edge: usize,
        from_meters: f64,
        to_meters: f64,
    ) -> (Vec<f64>, Vec<f64>) {
        self.sub_edge_path_with(edge, from_meters, to_meters, libm::cos, libm::hypot)
    }

    /// `sub_edge_path` with the browser's cosine and hypotenuse, for drawings that must match the web's
    /// to the last bit; routing keeps libm's, which is the same on every target.
    pub(crate) fn sub_edge_path_as_web(
        &self,
        edge: usize,
        from_meters: f64,
        to_meters: f64,
    ) -> (Vec<f64>, Vec<f64>) {
        self.sub_edge_path_with(
            edge,
            from_meters,
            to_meters,
            crate::js::js_cos,
            crate::js::js_hypot,
        )
    }

    fn sub_edge_path_with(
        &self,
        edge: usize,
        from_meters: f64,
        to_meters: f64,
        cos: fn(f64) -> f64,
        hypot: fn(f64, f64) -> f64,
    ) -> (Vec<f64>, Vec<f64>) {
        let (lngs, lats) = self.edge_path(edge);
        let cos_lat = cos(lats[0] * (std::f64::consts::PI / 180.0));
        let mut cumulative = vec![0.0; lngs.len()];
        for vertex in 1..lngs.len() {
            let delta_x = (lngs[vertex] - lngs[vertex - 1]) * cos_lat;
            let delta_y = lats[vertex] - lats[vertex - 1];
            cumulative[vertex] = cumulative[vertex - 1] + hypot(delta_x, delta_y);
        }
        let total = cumulative[lngs.len() - 1];
        let scale = if total > 0.0 {
            self.length(edge) / total
        } else {
            0.0
        };
        let at = |distance: f64| -> (f64, f64) {
            if scale == 0.0 {
                return (lngs[0], lats[0]);
            }
            let raw = distance / scale;
            let mut vertex = 1;
            while vertex < lngs.len() - 1 && cumulative[vertex] < raw {
                vertex += 1;
            }
            let span = cumulative[vertex] - cumulative[vertex - 1];
            let param = if span > 0.0 {
                (raw - cumulative[vertex - 1]) / span
            } else {
                0.0
            };
            (
                lngs[vertex - 1] + param * (lngs[vertex] - lngs[vertex - 1]),
                lats[vertex - 1] + param * (lats[vertex] - lats[vertex - 1]),
            )
        };
        let (start_lng, start_lat) = at(from_meters);
        let mut out_lngs = vec![start_lng];
        let mut out_lats = vec![start_lat];
        for vertex in 0..lngs.len() {
            let along = cumulative[vertex] * scale;
            if along > from_meters && along < to_meters {
                out_lngs.push(lngs[vertex]);
                out_lats.push(lats[vertex]);
            }
        }
        let (end_lng, end_lat) = at(to_meters);
        out_lngs.push(end_lng);
        out_lats.push(end_lat);
        (out_lngs, out_lats)
    }

    /// The graph's quantization: origin longitude, origin latitude and degrees per unit.
    pub fn quantization(&self) -> (f64, f64, f64) {
        (self.origin_lng, self.origin_lat, self.scale)
    }
}

/// CSCL's physicalid (or an OSM way id) with the sidewalk's side label and ordinal.
pub fn durable_key(source_id: u32, side: u8, ordinal: u8) -> u64 {
    u64::from(source_id) * DURABLE_SOURCE_STRIDE
        + u64::from(side) * DURABLE_SIDE_STRIDE
        + u64::from(ordinal)
}

/// The graph's 32-bit zigzag varint, wrapping as the TS's int32 arithmetic does; a truncated blob reads 0s.
pub(crate) fn zigzag_varint(bytes: &[u8], cursor: &mut usize) -> i32 {
    let mut value: i32 = 0;
    let mut shift: u32 = 0;
    loop {
        let byte = bytes.get(*cursor).copied().unwrap_or(0);
        *cursor += 1;
        value |= i32::from(byte & 0x7f).wrapping_shl(shift);
        shift += 7;
        if byte & 0x80 == 0 {
            break;
        }
    }
    ((value as u32) >> 1) as i32 ^ -(value & 1)
}

/// A column found in the directory, or one to be read as zeros.
struct Pending {
    offset: Option<usize>,
    count: usize,
}

fn make<T: Scalar>(pending: Pending, bytes: &mut Vec<u8>) -> Column<T> {
    match pending.offset {
        Some(offset) => Column::new(offset, pending.count),
        None => {
            let at = bytes.len();
            bytes.resize(at + pending.count * T::SIZE, 0);
            Column::new(at, pending.count)
        }
    }
}

fn id_list(
    reader: &Reader,
    (offset, length): (usize, usize),
    name: &str,
) -> Result<Vec<u32>, DecodeError> {
    if offset == 0 {
        Ok(Vec::new())
    } else if length % 4 != 0 {
        Err(DecodeError::Invalid(format!(
            "{name}: {length} bytes is not whole edge ids"
        )))
    } else {
        (0..length / 4)
            .map(|index| reader.u32(offset + index * 4))
            .collect()
    }
}

/// A u32 count, then (u32 edge, u16 a-stop name, u16 b-stop name).
fn decode_ferry_endpoints(
    reader: &Reader,
    offset: usize,
    names: &[String],
) -> Result<HashMap<u32, (String, String)>, DecodeError> {
    let mut map = HashMap::new();
    if offset == 0 || offset + 4 > reader.bytes.len() {
        return Ok(map);
    }
    let name = |id: u16| names.get(usize::from(id)).cloned().unwrap_or_default();
    let count = reader.usize(offset)?;
    let mut at = offset + 4;
    for _ in 0..count {
        let edge = reader.u32(at)?;
        map.insert(edge, (name(reader.u16(at + 4)?), name(reader.u16(at + 6)?)));
        at += 8;
    }
    Ok(map)
}

/// Route, board, ride and door records; an older graph lacks doors, so stop at the table's own length.
fn decode_transit_tables(
    reader: &Reader,
    offset: usize,
    table_bytes: usize,
    names: &[String],
) -> Result<TransitTables, DecodeError> {
    let mut tables = TransitTables::default();
    if offset == 0 || offset + 4 > reader.bytes.len() {
        return Ok(tables);
    }
    reader.slice(offset, table_bytes)?;
    let name = |id: u16| names.get(usize::from(id)).cloned().unwrap_or_default();
    let hex = |at: usize| -> Result<String, DecodeError> {
        Ok(format!(
            "#{:02x}{:02x}{:02x}",
            reader.u8(at)?,
            reader.u8(at + 1)?,
            reader.u8(at + 2)?
        ))
    };
    let route_count = reader.usize(offset)?;
    let mut at = offset + 4;
    for _ in 0..route_count {
        tables.routes.push(TransitRoute {
            color: hex(at)?,
            text_color: hex(at + 3)?,
            short_name: name(reader.u16(at + 6)?),
            long_name: name(reader.u16(at + 8)?),
            id: name(reader.u16(at + 10)?),
        });
        at += 12;
    }
    let board_count = reader.usize(at)?;
    at += 4;
    for _ in 0..board_count {
        let edge = reader.u32(at)?;
        tables.boards.insert(
            edge,
            BoardRecord {
                lane: reader.u32(at + 4)?,
                stop: reader.u16(at + 10)?,
            },
        );
        tables
            .route_of
            .insert(edge, usize::from(reader.u16(at + 8)?));
        at += 12;
    }
    let ride_count = reader.usize(at)?;
    at += 4;
    for _ in 0..ride_count {
        tables
            .route_of
            .insert(reader.u32(at)?, usize::from(reader.u16(at + 4)?));
        at += 8;
    }
    let end = offset + table_bytes;
    if at + 4 <= end {
        let door_count = reader.usize(at)?;
        at += 4;
        let mut index = 0;
        while index < door_count && at + 8 <= end {
            tables.doors.insert(
                reader.u32(at)?,
                DoorStreet {
                    street: name(reader.u16(at + 4)?),
                    side: Side::from_bits(reader.u8(at + 6)?),
                },
            );
            at += 8;
            index += 1;
        }
    }
    Ok(tables)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_tags_are_fnv1a() {
        assert_eq!(column_tag(""), 0x811c_9dc5);
        assert_eq!(column_tag("a"), 0xe40c_292c);
    }

    #[test]
    fn zigzag_reads_signed_values() {
        let mut cursor = 0;
        assert_eq!(zigzag_varint(&[0x03], &mut cursor), -2);
        cursor = 0;
        assert_eq!(zigzag_varint(&[0xac, 0x02], &mut cursor), 150);
    }

    #[test]
    fn refuses_a_newer_graph() {
        let mut bytes = vec![0; HEADER_BYTES];
        bytes[..4].copy_from_slice(b"GRPH");
        bytes[4] = 14;
        let error = Graph::decode(bytes, GraphIdentity::default()).err();
        assert!(matches!(error, Some(DecodeError::TooNew { found: 14, .. })));
    }

    #[test]
    fn refuses_another_format() {
        let error = Graph::decode(b"TSCH\x01\x00".to_vec(), GraphIdentity::default()).err();
        assert_eq!(error, Some(DecodeError::BadMagic { expected: "GRPH" }));
    }
}
