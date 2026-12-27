//! `RPC2`: the pipelines a game has needed, without the words of any graphics
//! API. One session on a Mac gives Linux and Windows a warm list.
//!
//! Like `RPC1` it is a journal: a header, then records, each complete in itself.
//! All numbers are little-endian.
//!
//! ```text
//! header   "RPC2"  u32 version = 1  u32 flags = 0  u32 crc32 of these 12 bytes
//! record   u32 kind  u32 length  payload  u32 crc32 of kind, length and payload
//! kind 1   program:  u32 stage (0 vertex, 1 fragment)  u64 hash  HLSL text
//! kind 2   pipeline: u64 vertex hash  u64 fragment hash  35 x u32 render state
//!                    u32 attribute mask  u32 layout stride  u8 count
//!                    16 x u8 attributes  16 x i8 slots  u32 vertex stride
//!                    u32 target format  u32 target count  u32 topology
//! ```
//!
//! A pipeline comes after its programs. The list holds the game's shaders: it
//! stays on the player's machine, like `shaders.bin`.

use crate::render::{Format, MAX_COLOR_TARGETS, MAX_VERTEX_ATTRIBUTES, RenderState, Topology, VertexLayout};
use core::fmt;
use std::collections::{HashMap, HashSet};

/// The first four bytes.
pub const MAGIC: [u8; 4] = *b"RPC2";
/// The version this module writes, and the only one it reads.
pub const VERSION: u32 = 1;
/// Longest program text. The decompilers' own buffers are smaller.
pub const MAX_TEXT: usize = 4 << 20;

const HEADER: usize = 16;
const KIND_PROGRAM: u32 = 1;
const KIND_PIPELINE: u32 = 2;
const PIPELINE_BYTES: usize = 16 + RenderState::COUNT * 4 + 8 + 1 + 2 * MAX_VERTEX_ATTRIBUTES + 16;

/// Which half of a pipeline a program is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[repr(u32)]
pub enum Stage {
    /// `RSX_SHADER_STAGE_VERTEX`
    Vertex = 0,
    /// `RSX_SHADER_STAGE_FRAGMENT`
    Fragment = 1,
}

impl Stage {
    /// The stage for a C value.
    pub const fn from_raw(raw: u32) -> Option<Self> {
        match raw {
            0 => Some(Self::Vertex),
            1 => Some(Self::Fragment),
            _ => None,
        }
    }
}

/// The hash the Metal backend uses for `RPC1`, so both lists name a program
/// alike. FNV-1a with that file's own start value.
pub fn hlsl_hash(text: &[u8]) -> u64 {
    text.iter().fold(1_469_598_103_934_665_603, |h, b| (h ^ u64::from(*b)).wrapping_mul(1_099_511_628_211))
}

/// One pipeline: everything Metal, Vulkan or D3D12 needs to build it ahead.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[allow(missing_docs)]
pub struct PipelineRecord {
    pub vertex: u64,
    pub fragment: u64,
    pub state: RenderState,
    pub layout: VertexLayout,
    pub stride: u32,
    pub target_format: Format,
    pub target_count: u32,
    /// Known only at the first draw: `pipeline_create` does not get it.
    pub topology: Topology,
}

/// Why something was refused.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CacheError {
    /// Not an `RPC2` file.
    BadMagic,
    /// Another version.
    BadVersion(u32),
    /// The file ends inside the header or a record.
    Truncated,
    /// A checksum does not match.
    BadChecksum,
    /// A record of an unknown kind.
    BadKind(u32),
    /// A program that is empty, too long, holds a NUL or is not its hash.
    BadProgram,
    /// A pipeline with an impossible value.
    BadPipeline,
    /// A pipeline whose program is not in the list.
    MissingProgram(u64),
    /// Two texts with one hash.
    HashCollision(u64),
}

impl fmt::Display for CacheError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadMagic => f.write_str("not a pipeline list"),
            Self::BadVersion(v) => write!(f, "pipeline list of version {v}"),
            Self::Truncated => f.write_str("the pipeline list is cut short"),
            Self::BadChecksum => f.write_str("the pipeline list is damaged"),
            Self::BadKind(k) => write!(f, "unknown record {k} in the pipeline list"),
            Self::BadProgram => f.write_str("bad program"),
            Self::BadPipeline => f.write_str("bad pipeline"),
            Self::MissingProgram(h) => write!(f, "program {h:016x} is missing"),
            Self::HashCollision(h) => write!(f, "two programs share the hash {h:016x}"),
        }
    }
}

impl std::error::Error for CacheError {}

const CRC_TABLE: [u32; 256] = {
    let mut table = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut bit = 0;
        while bit < 8 {
            c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 };
            bit += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
};

/// CRC-32 as in zip and PNG.
pub fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |c, b| CRC_TABLE[usize::from(c as u8 ^ b)] ^ (c >> 8))
}

/// The list.
#[derive(Clone, Default, Debug)]
pub struct PipelineCache {
    programs: HashMap<(Stage, u64), Vec<u8>>,
    /// What tells two pipelines apart; see `identity`.
    known: HashSet<Vec<u8>>,
    pipelines: Vec<PipelineRecord>,
    /// The file so far, in the order things were added.
    bytes: Vec<u8>,
    /// How much of `bytes` [`Self::take_new`] has given out.
    taken: usize,
}

impl PipelineRecord {
    fn check(&self) -> Result<(), CacheError> {
        let layout = &self.layout;
        // One layout belongs to each mask, so any other bytes are damage.
        let good = VertexLayout::from_mask(layout.mask) == *layout
            && self.stride >= layout.stride
            && self.stride <= 4096
            && self.target_format != Format::None
            && (1..=MAX_COLOR_TARGETS as u32).contains(&self.target_count)
            && self.topology != Topology::Unsupported;
        if good { Ok(()) } else { Err(CacheError::BadPipeline) }
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(PIPELINE_BYTES);
        out.extend(self.vertex.to_le_bytes());
        out.extend(self.fragment.to_le_bytes());
        for word in self.state.to_words() {
            out.extend(word.to_le_bytes());
        }
        out.extend(self.layout.mask.to_le_bytes());
        out.extend(self.layout.stride.to_le_bytes());
        out.push(self.layout.count);
        out.extend(self.layout.attrs);
        out.extend(self.layout.slot_by_attr.map(|s| s as u8));
        for word in [self.stride, self.target_format as u32, self.target_count, self.topology as u32] {
            out.extend(word.to_le_bytes());
        }
        out
    }

    /// The engine's own rule (`rsx_draw_engine_hash_render_state`): the alpha
    /// reference lives in a constant, so a fade must not make a new pipeline
    /// every frame.
    fn identity(&self) -> Vec<u8> {
        let mut same = *self;
        same.state.alpha_ref_raw = 0;
        same.state.alpha_ref_format = 0;
        same.encode()
    }

    fn decode(payload: &[u8]) -> Option<Self> {
        if payload.len() != PIPELINE_BYTES {
            return None;
        }
        let mut r = Cursor(payload);
        let record = Self {
            vertex: r.u64()?,
            fragment: r.u64()?,
            state: {
                let mut words = [0u32; RenderState::COUNT];
                for w in &mut words {
                    *w = r.u32()?;
                }
                RenderState::from_words(&words)
            },
            layout: VertexLayout {
                mask: r.u32()?,
                stride: r.u32()?,
                count: r.take::<1>()?[0],
                attrs: r.take()?,
                slot_by_attr: r.take::<MAX_VERTEX_ATTRIBUTES>()?.map(|b| b as i8),
            },
            stride: r.u32()?,
            target_format: Format::from_raw(r.u32()?)?,
            target_count: r.u32()?,
            topology: Topology::from_raw(r.u32()?)?,
        };
        Some(record)
    }
}

struct Cursor<'a>(&'a [u8]);

impl<'a> Cursor<'a> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (head, rest) = self.0.split_first_chunk::<N>()?;
        self.0 = rest;
        Some(*head)
    }
    fn slice(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(n)?;
        self.0 = rest;
        Some(head)
    }
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }
}

fn header() -> [u8; HEADER] {
    let mut h = [0; HEADER];
    h[..4].copy_from_slice(&MAGIC);
    h[4..8].copy_from_slice(&VERSION.to_le_bytes());
    let crc = crc32(&h[..12]);
    h[12..].copy_from_slice(&crc.to_le_bytes());
    h
}

impl PipelineCache {
    /// An empty list.
    pub fn new() -> Self {
        Self { bytes: header().to_vec(), ..Self::default() }
    }

    fn append(&mut self, kind: u32, payload: &[u8]) {
        let start = self.bytes.len();
        self.bytes.extend(kind.to_le_bytes());
        self.bytes.extend((payload.len() as u32).to_le_bytes());
        self.bytes.extend(payload);
        let crc = crc32(&self.bytes[start..]);
        self.bytes.extend(crc.to_le_bytes());
    }

    /// Adds a program and returns its hash. A known one is not added again.
    pub fn add_program(&mut self, stage: Stage, hlsl: &[u8]) -> Result<u64, CacheError> {
        if hlsl.is_empty() || hlsl.len() > MAX_TEXT || hlsl.contains(&0) {
            return Err(CacheError::BadProgram);
        }
        let hash = hlsl_hash(hlsl);
        match self.programs.get(&(stage, hash)) {
            Some(known) if known == hlsl => return Ok(hash),
            Some(_) => return Err(CacheError::HashCollision(hash)),
            None => {}
        }
        let mut payload = Vec::with_capacity(12 + hlsl.len());
        payload.extend((stage as u32).to_le_bytes());
        payload.extend(hash.to_le_bytes());
        payload.extend(hlsl);
        self.append(KIND_PROGRAM, &payload);
        self.programs.insert((stage, hash), hlsl.to_vec());
        Ok(hash)
    }

    /// Adds a pipeline. False: it was known.
    pub fn add_pipeline(&mut self, record: &PipelineRecord) -> Result<bool, CacheError> {
        record.check()?;
        for key in [(Stage::Vertex, record.vertex), (Stage::Fragment, record.fragment)] {
            if !self.programs.contains_key(&key) {
                return Err(CacheError::MissingProgram(key.1));
            }
        }
        if !self.known.insert(record.identity()) {
            return Ok(false);
        }
        self.append(KIND_PIPELINE, &record.encode());
        self.pipelines.push(*record);
        Ok(true)
    }

    /// The text of a program.
    pub fn program(&self, stage: Stage, hash: u64) -> Option<&[u8]> {
        self.programs.get(&(stage, hash)).map(Vec::as_slice)
    }
    /// How many programs there are.
    pub fn program_count(&self) -> usize {
        self.programs.len()
    }
    /// The pipelines in the order they were added.
    pub fn pipelines(&self) -> &[PipelineRecord] {
        &self.pipelines
    }

    /// The whole file. The same additions in the same order give the same bytes.
    pub fn to_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// What is new since the last call, to be appended to the file. The first
    /// call on a new list includes the header.
    pub fn take_new(&mut self) -> &[u8] {
        let from = core::mem::replace(&mut self.taken, self.bytes.len());
        &self.bytes[from..]
    }

    /// Reads a file. Any damage refuses all of it.
    pub fn from_bytes(data: &[u8]) -> Result<Self, CacheError> {
        let (list, used, problem) = Self::read(data)?;
        match problem {
            Some(e) => Err(e),
            None => {
                debug_assert_eq!(used, data.len());
                Ok(list)
            }
        }
    }

    /// Reads a file up to the first damaged record, as after a crash. Returns
    /// the length of the good part: cut the file there before appending. Only a
    /// bad header refuses it.
    pub fn recover(data: &[u8]) -> Result<(Self, usize), CacheError> {
        Self::read(data).map(|(list, used, _)| (list, used))
    }

    fn read(data: &[u8]) -> Result<(Self, usize, Option<CacheError>), CacheError> {
        let mut r = Cursor(data);
        if r.take() != Some(MAGIC) {
            return Err(if MAGIC.starts_with(data) { CacheError::Truncated } else { CacheError::BadMagic });
        }
        let (Some(version), Some(flags), Some(crc)) = (r.u32(), r.u32(), r.u32()) else {
            return Err(CacheError::Truncated);
        };
        if crc != crc32(&data[..12]) {
            return Err(CacheError::BadChecksum);
        }
        if version != VERSION || flags != 0 {
            return Err(CacheError::BadVersion(version));
        }
        let mut list = Self::new();
        let mut used = HEADER;
        let mut problem = None;
        while used < data.len() {
            match list.read_record(&data[used..]) {
                Ok(n) => used += n,
                Err(e) => {
                    problem = Some(e);
                    break;
                }
            }
        }
        // The bytes as they are in the file, duplicates included, so that
        // `take_new` gives exactly what the file does not have yet.
        list.bytes = data[..used].to_vec();
        list.taken = used;
        Ok((list, used, problem))
    }

    fn read_record(&mut self, data: &[u8]) -> Result<usize, CacheError> {
        let mut r = Cursor(data);
        let (Some(kind), Some(len)) = (r.u32(), r.u32()) else { return Err(CacheError::Truncated) };
        let len = usize::try_from(len).map_err(|_| CacheError::Truncated)?;
        let (Some(payload), Some(crc)) = (r.slice(len), r.u32()) else { return Err(CacheError::Truncated) };
        if crc != crc32(&data[..8 + len]) {
            return Err(CacheError::BadChecksum);
        }
        match kind {
            KIND_PROGRAM => {
                let mut p = Cursor(payload);
                let stage = p.u32().and_then(Stage::from_raw).ok_or(CacheError::BadProgram)?;
                let hash = p.u64().ok_or(CacheError::BadProgram)?;
                if self.add_program(stage, p.0)? != hash {
                    return Err(CacheError::BadProgram);
                }
            }
            KIND_PIPELINE => {
                let record = PipelineRecord::decode(payload).ok_or(CacheError::BadPipeline)?;
                self.add_pipeline(&record)?;
            }
            other => return Err(CacheError::BadKind(other)),
        }
        Ok(8 + len + 4)
    }
}
