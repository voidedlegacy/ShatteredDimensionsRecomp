//! `RPC2`: what goes in comes out, everything once, and no damaged byte passes.

use core::ffi::c_int;
use core::ptr::{null, null_mut};
use shattered_platform::c_api::*;
use shattered_platform::pipeline_cache::*;
use shattered_platform::render::*;

const VS: &[u8] = b"float4 vs() : SV_Position { return 0; }";
const PS: &[u8] = b"float4 ps() : SV_Target { return 1; }";

fn record(vertex: u64, fragment: u64, n: u32) -> PipelineRecord {
    PipelineRecord {
        vertex,
        fragment,
        state: RenderState::from_words(&core::array::from_fn(|i| n * 1000 + i as u32)),
        layout: VertexLayout::from_mask(0x8001 | n << 3),
        stride: 256,
        target_format: Format::R16G16B16A16F,
        target_count: 3,
        topology: Topology::TriangleStrip,
    }
}

/// Two programs and three pipelines.
fn sample() -> PipelineCache {
    let mut c = PipelineCache::new();
    let v = c.add_program(Stage::Vertex, VS).expect("program");
    let f = c.add_program(Stage::Fragment, PS).expect("program");
    for n in 0..3 {
        assert_eq!(c.add_pipeline(&record(v, f, n)), Ok(true));
    }
    c
}

fn read_error(bytes: &[u8]) -> CacheError {
    PipelineCache::from_bytes(bytes).expect_err("must be refused")
}

/// Start and end of every record.
fn records(bytes: &[u8]) -> Vec<(usize, usize)> {
    let (mut at, mut out) = (16, Vec::new());
    while at < bytes.len() {
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().expect("4 bytes")) as usize;
        out.push((at, at + 12 + len));
        at += 12 + len;
    }
    out
}

/// Makes the checksum of a changed header or record right again.
fn reseal(bytes: &mut [u8], (from, to): (usize, usize)) {
    let crc = crc32(&bytes[from..to - 4]);
    bytes[to - 4..to].copy_from_slice(&crc.to_le_bytes());
}

#[test]
fn round_trip() {
    let a = sample();
    let b = PipelineCache::from_bytes(a.to_bytes()).expect("reads");
    assert_eq!(b.pipelines(), a.pipelines());
    assert_eq!(b.to_bytes(), a.to_bytes());
    let p = b.pipelines()[2];
    assert_eq!(p, record(p.vertex, p.fragment, 2));
    assert_eq!((b.program(Stage::Vertex, p.vertex), b.program(Stage::Fragment, p.fragment)), (Some(VS), Some(PS)));
    assert_eq!(b.program(Stage::Fragment, p.vertex), None);
    assert_eq!(PipelineCache::from_bytes(PipelineCache::new().to_bytes()).expect("an empty list").pipelines(), []);
}

#[test]
fn the_format_is_fixed() {
    // Written down as numbers, so that a change of the format cannot pass by
    // changing the writer and the reader together.
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    let mut fnv = 1_469_598_103_934_665_603u64;
    for b in b"ab" {
        fnv = (fnv ^ u64::from(*b)).wrapping_mul(1_099_511_628_211);
    }
    assert_eq!(hlsl_hash(b"ab"), fnv);

    let c = sample();
    let b = c.to_bytes();
    assert_eq!(&b[..12], b"RPC2\x01\0\0\0\0\0\0\0");
    let at = records(b);
    assert_eq!(at.iter().map(|r| r.1 - r.0).collect::<Vec<_>>(), [24 + VS.len(), 24 + PS.len(), 225, 225, 225]);
    let p = &b[at[3].0..];
    let word = |o: usize| u32::from_le_bytes(p[o..o + 4].try_into().expect("4 bytes"));
    assert_eq!((word(0), word(4)), (2, 213));
    assert_eq!(p[8..16], hlsl_hash(VS).to_le_bytes());
    assert_eq!(p[16..24], hlsl_hash(PS).to_le_bytes());
    assert_eq!((word(24), word(24 + 34 * 4)), (1000, 1034));
    assert_eq!((word(164), word(168), p[172]), (0x8009, 48, 3));
    assert_eq!(p[173..176], [0, 3, 15]);
    assert_eq!((p[189], p[190], p[192], p[204]), (0, 0xFF, 1, 2));
    assert_eq!([word(205), word(209), word(213), word(217)], [256, 10, 3, 5]);
}

#[test]
fn everything_is_kept_once() {
    let mut c = sample();
    let before = c.to_bytes().to_vec();
    let p = c.pipelines()[1];
    assert_eq!(c.add_program(Stage::Vertex, VS), Ok(p.vertex));
    assert_eq!(c.add_pipeline(&p), Ok(false));
    // A fade moves the alpha reference; the engine builds no pipeline for it.
    let mut fade = p;
    (fade.state.alpha_ref_raw, fade.state.alpha_ref_format) = (77, 78);
    assert_eq!(c.add_pipeline(&fade), Ok(false));
    assert_eq!(c.to_bytes(), before);

    // Every other field makes another pipeline.
    let mut added = 0;
    for i in (0..RenderState::COUNT).filter(|i| !RenderState::FIELDS[*i].starts_with("alpha_ref")) {
        let mut words = p.state.to_words();
        words[i] ^= 0x8000;
        assert_eq!(c.add_pipeline(&PipelineRecord { state: RenderState::from_words(&words), ..p }), Ok(true), "{i}");
        added += 1;
    }
    assert_eq!(added, 33);
    let g = c.add_program(Stage::Fragment, b"other").expect("program");
    for other in [
        PipelineRecord { fragment: g, ..p },
        PipelineRecord { layout: VertexLayout::from_mask(3), ..p },
        PipelineRecord { stride: 260, ..p },
        PipelineRecord { target_format: Format::R8, ..p },
        PipelineRecord { target_count: 1, ..p },
        PipelineRecord { topology: Topology::Lines, ..p },
    ] {
        assert_eq!(c.add_pipeline(&other), Ok(true), "{other:?}");
    }
    let n = c.pipelines().len();
    assert_eq!(PipelineCache::from_bytes(c.to_bytes()).expect("reads").pipelines().len(), n);

    // Two sessions that appended the same pipeline.
    let mut twice = before.clone();
    let last = records(&before)[4];
    twice.extend(&before[last.0..last.1]);
    assert_eq!(PipelineCache::from_bytes(&twice).expect("harmless").pipelines().len(), 3);
}

#[test]
fn a_journal_grows_by_what_is_new() {
    let mut c = PipelineCache::new();
    let mut file = c.take_new().to_vec();
    assert_eq!(file.len(), 16);
    let v = c.add_program(Stage::Vertex, VS).expect("program");
    let f = c.add_program(Stage::Fragment, PS).expect("program");
    file.extend(c.take_new());
    c.add_pipeline(&record(v, f, 1)).expect("pipeline");
    file.extend(c.take_new());
    assert_eq!(c.take_new(), []);
    assert_eq!(file, c.to_bytes());

    // The next session goes on where the file ends.
    let mut next = PipelineCache::from_bytes(&file).expect("reads");
    assert_eq!(next.take_new(), []);
    next.add_pipeline(&record(v, f, 1)).expect("known");
    assert_eq!(next.take_new(), []);
    next.add_pipeline(&record(v, f, 2)).expect("new");
    file.extend(next.take_new());
    assert_eq!(PipelineCache::from_bytes(&file).expect("reads").pipelines().len(), 2);
}

#[test]
fn bad_magic_and_version() {
    let good = sample().to_bytes().to_vec();
    let mut b = good.clone();
    b[..4].copy_from_slice(b"RPC1");
    assert_eq!(read_error(&b), CacheError::BadMagic);
    assert_eq!(read_error(b"no list at all, but long enough"), CacheError::BadMagic);
    for version in [0, 2, u32::MAX] {
        let mut b = good.clone();
        b[4..8].copy_from_slice(&version.to_le_bytes());
        assert_eq!(read_error(&b), CacheError::BadChecksum, "damage, not a version");
        reseal(&mut b, (0, 16));
        assert_eq!(read_error(&b), CacheError::BadVersion(version));
        assert_eq!(PipelineCache::recover(&b).err(), Some(CacheError::BadVersion(version)));
    }
    let mut b = good;
    b[8] = 1;
    reseal(&mut b, (0, 16));
    assert!(matches!(read_error(&b), CacheError::BadVersion(_)), "flags of the future");
}

#[test]
fn no_flipped_bit_passes() {
    let good = sample().to_bytes().to_vec();
    for i in 0..good.len() {
        for bit in 0..8 {
            let mut b = good.clone();
            b[i] ^= 1 << bit;
            assert!(PipelineCache::from_bytes(&b).is_err(), "byte {i} bit {bit}");
        }
    }
}

#[test]
fn a_file_cut_anywhere() {
    let good = sample().to_bytes().to_vec();
    let at = records(&good);
    let ends: Vec<usize> = std::iter::once(16).chain(at.iter().map(|r| r.1)).collect();
    for n in 0..good.len() {
        let cut = &good[..n];
        if ends.contains(&n) {
            assert!(PipelineCache::from_bytes(cut).is_ok(), "{n}: whole records");
            continue;
        }
        assert_eq!(read_error(cut), CacheError::Truncated, "{n}");
        match PipelineCache::recover(cut) {
            Err(e) => assert!(n < 16 && e == CacheError::Truncated, "{n}"),
            Ok((mut list, used)) => {
                assert_eq!(Some(&used), ends.iter().rfind(|e| **e <= n), "{n}");
                // Cut there and go on: the file is whole again.
                let (v, f) = (list.add_program(Stage::Vertex, VS), list.add_program(Stage::Fragment, PS));
                for k in 0..3 {
                    list.add_pipeline(&record(v.expect("program"), f.expect("program"), k)).expect("pipeline");
                }
                let mut file = good[..used].to_vec();
                file.extend(list.take_new());
                assert_eq!(file, good, "{n}");
            }
        }
    }
}

#[test]
fn a_damaged_record_ends_the_list_there() {
    let good = sample().to_bytes().to_vec();
    let at = records(&good);
    let mut b = good.clone();
    b[at[3].0 + 40] ^= 0x10;
    assert_eq!(read_error(&b), CacheError::BadChecksum);
    let (list, used) = PipelineCache::recover(&b).expect("the start is good");
    assert_eq!((list.pipelines().len(), used), (1, at[3].0));
}

#[test]
fn records_that_make_no_sense_with_a_right_checksum() {
    let good = sample().to_bytes().to_vec();
    let at = records(&good);
    let changed = |record: usize, offset: usize, value: u32| {
        let mut b = good.clone();
        let o = at[record].0 + offset;
        b[o..o + 4].copy_from_slice(&value.to_le_bytes());
        reseal(&mut b, at[record]);
        read_error(&b)
    };
    assert_eq!(changed(0, 0, 9), CacheError::BadKind(9));
    assert_eq!(changed(0, 8, 2), CacheError::BadProgram, "stage");
    assert_eq!(changed(0, 12, 1), CacheError::BadProgram, "hash");
    assert_eq!(changed(0, 20, 0), CacheError::BadProgram, "a NUL in the text");
    assert!(matches!(changed(2, 8, 5), CacheError::MissingProgram(_)));
    assert_eq!(changed(2, 164, 0x7), CacheError::BadPipeline, "a mask that is not the layout's");
    assert_eq!(changed(2, 173, 0x0707_0707), CacheError::BadPipeline, "attributes");
    assert_eq!(changed(2, 205, 16), CacheError::BadPipeline, "a stride smaller than the vertex");
    assert_eq!(changed(2, 209, 13), CacheError::BadPipeline, "format");
    assert_eq!(changed(2, 209, 0), CacheError::BadPipeline, "no format");
    assert_eq!(changed(2, 213, 5), CacheError::BadPipeline, "five targets");
    assert_eq!(changed(2, 217, 6), CacheError::BadPipeline, "topology");
    // A pipeline in front of its programs.
    let mut b = good[..16].to_vec();
    b.extend(&good[at[2].0..at[2].1]);
    assert!(matches!(read_error(&b), CacheError::MissingProgram(_)));
    // A length far past the end must not be believed.
    let mut b = good.clone();
    b[at[0].0 + 4..at[0].0 + 8].copy_from_slice(&u32::MAX.to_le_bytes());
    assert_eq!(read_error(&b), CacheError::Truncated);
}

#[test]
fn additions_that_are_refused() {
    let mut c = sample();
    let before = c.to_bytes().to_vec();
    let p = c.pipelines()[0];
    assert_eq!(c.add_program(Stage::Vertex, b""), Err(CacheError::BadProgram));
    assert_eq!(c.add_program(Stage::Vertex, b"a\0b"), Err(CacheError::BadProgram));
    assert_eq!(c.add_program(Stage::Vertex, &vec![b'a'; MAX_TEXT + 1]), Err(CacheError::BadProgram));
    assert_eq!(c.add_pipeline(&PipelineRecord { vertex: 1, ..p }), Err(CacheError::MissingProgram(1)));
    // The stage counts: a vertex program is not a fragment program.
    let swapped = PipelineRecord { vertex: p.fragment, fragment: p.vertex, ..p };
    assert_eq!(c.add_pipeline(&swapped), Err(CacheError::MissingProgram(p.fragment)));
    for bad in [
        PipelineRecord { target_count: 0, ..p },
        PipelineRecord { target_format: Format::None, ..p },
        PipelineRecord { topology: Topology::Unsupported, ..p },
        PipelineRecord { stride: 8, ..p },
    ] {
        assert_eq!(c.add_pipeline(&bad), Err(CacheError::BadPipeline));
    }
    assert_eq!(c.to_bytes(), before);
}

#[test]
fn the_c_functions() {
    let r = record(0, 0, 1);
    // SAFETY: every pointer is valid for the length beside it, and each list is
    // freed once.
    unsafe {
        let list = shattered_rpc2_new();
        let v = shattered_rpc2_add_program(list, 0, VS.as_ptr().cast(), VS.len());
        let f = shattered_rpc2_add_program(list, 1, PS.as_ptr().cast(), PS.len());
        assert_eq!((v, f), (hlsl_hash(VS), hlsl_hash(PS)));
        assert_eq!(shattered_rpc2_add_program(list, 2, PS.as_ptr().cast(), PS.len()), 0);
        let add = |list, state: *const RenderState, fmt, topology| {
            shattered_rpc2_add_pipeline(list, v, f, state, &raw const r.layout, 256, fmt, 3, topology)
        };
        assert_eq!(add(list, &raw const r.state, 10, 5), 1);
        assert_eq!(add(list, &raw const r.state, 10, 5), 0);
        assert_eq!(add(list, &raw const r.state, 99, 5), -8);
        assert_eq!(add(list, &raw const r.state, 10, 9), -8);
        assert_eq!(add(list, null(), 10, 5), -1);
        assert_eq!(add(null_mut(), &raw const r.state, 10, 5), -1);

        let mut len = 0;
        let new = shattered_rpc2_take_new(list, &raw mut len);
        let file = core::slice::from_raw_parts(new, len).to_vec();
        shattered_rpc2_take_new(list, &raw mut len);
        assert_eq!(len, 0);
        shattered_rpc2_free(list);
        shattered_rpc2_free(null_mut());

        let read = |data: &[u8], strict| {
            let (mut good, mut error): (usize, c_int) = (99, 99);
            let list = shattered_rpc2_read(data.as_ptr(), data.len(), strict, &raw mut good, &raw mut error);
            (list, good, error)
        };
        let cut = &file[..file.len() - 1];
        assert_eq!(read(cut, 1), (null_mut(), 0, -4));
        assert_eq!(read(b"RPC1............", 0), (null_mut(), 0, -2));
        let (list, good, error) = read(cut, 0);
        assert_eq!((shattered_rpc2_pipeline_count(list), good, error), (0, file.len() - 225, 0));
        shattered_rpc2_free(list);

        let (list, good, error) = read(&file, 1);
        assert_eq!((shattered_rpc2_pipeline_count(list), good, error), (1, file.len(), 0));
        let (mut hashes, mut numbers) = ([0u64; 2], [0u32; 4]);
        let (mut state, mut layout) = (RenderState::default(), VertexLayout::from_mask(0));
        let mut get = |i| {
            let (h, n) = (hashes.as_mut_ptr(), numbers.as_mut_ptr());
            shattered_rpc2_pipeline(list, i, h, &raw mut state, &raw mut layout, n)
        };
        assert_eq!((get(1), get(0)), (-1, 0));
        assert_eq!((hashes, numbers, state, layout), ([v, f], [256, 10, 3, 5], r.state, r.layout));
        let text = shattered_rpc2_program(list, 1, f, &raw mut len);
        assert_eq!(core::slice::from_raw_parts(text.cast::<u8>(), len), PS);
        assert!(shattered_rpc2_program(list, 0, f, &raw mut len).is_null());
        assert_eq!(shattered_rpc2_pipeline_count(null()), 0);
        shattered_rpc2_free(list);
    }
}
