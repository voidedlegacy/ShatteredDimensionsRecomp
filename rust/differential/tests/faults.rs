//! The comparison itself, for the functions after wave 1: a replacement that is
//! wrong in any one way has to fail it.
#![cfg_attr(not(have_recompiled), allow(dead_code, unused_imports))]

use differential::harness::{Access, Answers, Arena, DIRECT, Function};
use differential::{PpuContext, Random};

const FUNCTIONS: [Function; 10] = [
    Function::Memcpy, Function::Memset, Function::Memcmp, Function::Strcpy, Function::Strncpy,
    Function::Strcmp, Function::Strncmp, Function::Wcslen, Function::MeasureFrameTime, Function::ConvertPadData,
];

/// What is done to Rust's result.
#[derive(Clone, Copy, Debug)]
enum Fault {
    /// Flips this bit of this general register.
    Register(usize, u32),
    ConditionBit(u32),
    Counter,
    Carry,
    FloatPayload(usize),
    FloatSign(usize),
    VectorByte(usize),
    Link,
    /// Flips the lowest bit of the byte at this address.
    Byte(u32),
    RuntimeCalls,
}

const A: u32 = DIRECT + 0x100;
const B: u32 = DIRECT + 0x300;
const STACK: u32 = DIRECT + 0x800;

/// A plain call of each function, with the registers and bytes its result is in.
fn typical(random: &mut Random, function: Function) -> (Arena, PpuContext, Vec<usize>, Vec<u32>) {
    let (limits, tick, constants) = (0x0047_4FE0, 0x0078_D10C, 0x002A_CB20);
    let page = DIRECT..DIRECT + 0x2000;
    let mut ranges = vec![page];
    match function {
        Function::MeasureFrameTime => ranges.extend([limits..limits + 0x10, tick - 4..tick + 4]),
        Function::ConvertPadData => ranges.push(constants..constants + 0x28),
        _ => {}
    }
    let mut arena = Arena::new(random, &ranges);
    let text = b"a string of 33 bytes, terminated.\0";
    arena.put(A, text);
    arena.put(B, text);
    let mut c = random.context();
    c.gpr[1] = STACK.into();
    (c.gpr[3], c.gpr[4], c.gpr[5]) = (B.into(), A.into(), 40);
    let (registers, bytes) = match function {
        Function::Memcpy | Function::Memset => (vec![3], vec![B, B + 39, B + 40, B - 1]),
        Function::Memcmp | Function::Strcmp | Function::Strncmp => (vec![3], vec![]),
        Function::Strcpy => (vec![3], vec![B, B + 33, B + 34]),
        Function::Strncpy => (vec![3], vec![B, B + 39, B + 40]),
        Function::Wcslen => {
            arena.put(B + 40, &[0, 0]);
            (vec![3], vec![])
        }
        Function::MeasureFrameTime => {
            for (address, value) in [(limits, 0.0f32), (limits + 4, 1.0 / 120.0), (limits + 8, 1000.0), (limits + 12, 0.1), (tick, 1.0 / 79.8e6)] {
                arena.put32(address, value.to_bits());
            }
            arena.put32(B + 0x2A8, 1);
            arena.put(B + 0x2B0, &0u64.to_be_bytes());
            arena.put(B + 0x2B8, &1000u64.to_be_bytes());
            arena.put(B + 0x2CB, &[0]);
            (vec![1, 30, 31], vec![B + 0x2B7, B + 0x2BF, B + 0x2D0, STACK - 0xA0, STACK + 0x10])
        }
        Function::ConvertPadData => {
            for (i, value) in [1.0f32, 127.5, 1.0 / 127.5, 0.3, 0.0, 1.0 / 0.6, -1.0, 1.0 / 255.0, 1.0 / 1023.0].into_iter().enumerate() {
                arena.put32(constants + 4 * i as u32, value.to_bits());
            }
            arena.put32(B + 8, DIRECT + 0x40);
            arena.put32(DIRECT + 0x40, DIRECT + 0xA00);
            c.gpr[4] = 0;
            arena.put32(B + 0x1330, 0xC);
            (vec![1, 28], vec![DIRECT + 0xA00 + 0x20, DIRECT + 0xA00 + 0x5C, DIRECT + 0xA00 + 0x60, STACK - 0x50])
        }
        _ => unreachable!("tests/health.rs harms the results of these itself"),
    };
    (arena, c, registers, bytes)
}

#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
fn a_wrong_replacement_is_caught() {
    let mut random = Random(0xFA17_0002);
    let (mut caught, mut clean) = (0, 0);
    for function in FUNCTIONS {
        let (mut arena, c, registers, bytes) = typical(&mut random, function);
        let answers = Answers { times: &[200_000, 700_000], result: 0 };
        let mut faults = vec![
            Fault::Counter, Fault::Carry, Fault::Link, Fault::RuntimeCalls, Fault::Byte(DIRECT + 0x1F00),
            Fault::Register(0, 0), Fault::Register(9, 40), Fault::Register(11, 63), Fault::Register(12, 1),
        ];
        faults.extend((0..32).map(Fault::ConditionBit));
        faults.extend([1, 2, 7, 30].map(Fault::FloatPayload));
        faults.extend([0, 1, 31].map(Fault::FloatSign));
        faults.extend((2..7).map(Fault::VectorByte));
        faults.extend(registers.into_iter().flat_map(|r| [Fault::Register(r, 0), Fault::Register(r, 32)]));
        faults.extend(bytes.into_iter().map(Fault::Byte));

        let start = arena.memory.clone();
        arena.try_compare(function, &c, Access::Inline, answers, &mut |_, _, _, _| {})
            .unwrap_or_else(|error| panic!("unharmed: {error}"));
        clean += 1;
        for fault in faults {
            arena.memory.copy_from_slice(&start);
            let result = arena.try_compare(function, &c, Access::Inline, answers, &mut |c, memory, rust, calls| {
                if !rust {
                    return;
                }
                let flip = |f: f64, bit: u32| f64::from_bits(f.to_bits() ^ 1 << bit);
                match fault {
                    Fault::Register(register, bit) => c.gpr[register] ^= 1 << bit,
                    Fault::ConditionBit(bit) => c.cr ^= 1 << bit,
                    Fault::Counter => c.ctr ^= 1,
                    Fault::Carry => c.xer ^= 1 << 29,
                    Fault::FloatPayload(register) => c.fpr[register] = flip(c.fpr[register], 0),
                    Fault::FloatSign(register) => c.fpr[register] = flip(c.fpr[register], 63),
                    Fault::VectorByte(register) => c.vr[register].0[15] ^= 1,
                    Fault::Link => c.lr ^= 4,
                    Fault::Byte(address) => {
                        let word = &mut memory[address as usize / 8];
                        let mut bytes = word.to_ne_bytes();
                        bytes[address as usize % 8] ^= 1;
                        *word = u64::from_ne_bytes(bytes);
                    }
                    Fault::RuntimeCalls => calls.0 ^= 1,
                }
            });
            let error = result.expect_err(&format!("{function:?} with {fault:?} passed"));
            let part = match fault {
                Fault::Byte(_) => "memory differs",
                Fault::RuntimeCalls => "runtime calls differ",
                _ => "registers differ",
            };
            assert!(error.contains(part), "{function:?} with {fault:?}: {error}");
            caught += 1;
        }
    }
    assert_eq!((clean, caught), (10, 10 * 53 + 2 * 14 + 21));
    println!("faults: {caught} caught, {clean} unharmed runs agree");
}

/// A stray write between the compared ranges is found when the test ends.
#[test]
#[cfg_attr(not(have_recompiled), ignore = "needs the recompiled code of your own copy of the game")]
#[should_panic(expected = "a write far from where it belongs")]
fn a_far_stray_write_is_caught() {
    let mut random = Random(0xFA17_0003);
    let (mut arena, c, ..) = typical(&mut random, Function::ConvertPadData);
    let result = arena.try_compare(Function::ConvertPadData, &c, Access::Inline, Answers::default(), &mut |_, memory, rust, _| {
        if rust {
            memory[0x10_0000 / 8] = 1;
        }
    });
    assert!(result.is_ok(), "not one of the compared ranges");
    arena.finish();
}
