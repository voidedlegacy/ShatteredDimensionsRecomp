//! Controller state to the engine's axis values.

use crate::float::{div, mul, mul_add, narrow, select, single, sub, vector_mul};
use crate::gamelogic::widen_single;
use crate::guest::{GuestMemory, PpuContext, VectorRegister};

/// The constants: 1, the middle of a stick's range, what scales it to -1..1, the
/// dead zone, zero (a stick at that radius is not rescaled), what the rescaling
/// multiplies by, -1, and what scales pressure and motion values.
const CONSTANTS: u32 = 0x002A_CB20;
/// The conversion's output pointers, one for each controller, are listed at the
/// address in this field of the input manager.
const OUTPUTS: u32 = 8;
/// Controllers in the input manager: how far apart, and where the first one's
/// flags are. The pad data follows 8 bytes after the flags.
const CONTROLLER_SIZE: u64 = 136;
const FLAGS: u64 = 0x1330;
const HAS_PRESSURE: u32 = 4;
const HAS_MOTION: u32 = 8;

const ONE: u32 = 0x3F80_0000;

/// The buttons: offset of the 16-bit word in the pad data, bit, and offset of
/// the output, in the order they are written.
const BUTTONS: [(u32, u16, u32); 16] = [
    (4, 0x20, 0x44), (4, 0x80, 0x40), (4, 0x10, 0x48), (4, 0x40, 0x4C),
    (4, 0x01, 0x34), (4, 0x08, 0x30), (4, 0x04, 0x3C), (4, 0x02, 0x38),
    (6, 0x40, 0x00), (6, 0x20, 0x04), (6, 0x80, 0x08), (6, 0x10, 0x0C),
    (6, 0x01, 0x10), (6, 0x02, 0x14), (6, 0x04, 0x18), (6, 0x08, 0x1C),
];
/// The stick axes, x and y of the one and of the other: pad data to output.
const AXES: [(u32, u32); 4] = [(0x0C, 0x20), (0x0E, 0x24), (0x08, 0x28), (0x0A, 0x2C)];
/// How hard the buttons are pressed, which replaces the 1 from above.
const PRESSURES: [(u32, u32); 12] = [
    (0x10, 0x44), (0x12, 0x40), (0x14, 0x48), (0x16, 0x4C), (0x1C, 0x00), (0x1A, 0x04),
    (0x1E, 0x08), (0x18, 0x0C), (0x24, 0x10), (0x26, 0x14), (0x20, 0x18), (0x22, 0x1C),
];
const MOTIONS: [(u32, u32); 4] = [(0x28, 0x50), (0x2A, 0x54), (0x2C, 0x58), (0x2E, 0x5C)];

/// VSCR: flush numbers too small to be normal.
const NON_JAVA: u32 = 0x0001_0000;

/// Guest `0x2ACB48`: converts the pad data of controller r4 of the input manager
/// at r3 to singles.
///
/// A pressed button is written as 1; one that is not is left as it is, so the
/// caller clears the output first. A stick axis within the dead zone becomes 0,
/// then each stick is scaled along its direction so that the edge of the dead
/// zone is 0 and the outer tenth of its way is 1.
pub fn convert_pad_data(c: &mut PpuContext, memory: &impl GuestMemory) {
    let load = |address: u32| f64::from_bits(widen_single(memory.read_u32(address)));
    let constant = |i: u32| load(CONSTANTS + 4 * i);
    let (manager, port) = (c.gpr[3], c.gpr[4]);

    // The original's stack frame holds four registers it needs for scratch.
    let stack = (c.gpr[1] as u32).wrapping_sub(0x50);
    memory.write_u64(stack, c.gpr[1]);

    let outputs = memory.read_u32((manager as u32).wrapping_add(OUTPUTS));
    let controller = manager.wrapping_add(port.wrapping_mul(CONTROLLER_SIZE));
    let data = controller.wrapping_add(FLAGS + 8) as u32;
    let one = constant(0);
    let output = memory.read_u32(outputs.wrapping_add((port as u32) << 2));
    let buttons = [memory.read_u16(data.wrapping_add(4)), memory.read_u16(data.wrapping_add(6))];
    let out = |offset: u32| output.wrapping_add(offset);
    let axis = |offset: u32| load(out(offset));
    for i in 0..4 {
        memory.write_u64(stack.wrapping_add(0x30 + 8 * i), c.gpr[28 + i as usize]);
    }

    for (word, bit, to) in BUTTONS {
        if buttons[word as usize / 2 - 2] & bit != 0 {
            memory.write_u32(out(to), ONE);
        }
    }

    // The vector unit stores words at multiples of 4 only.
    let whole = |offset: u32| f32::from(memory.read_u16(data.wrapping_add(offset))).to_bits();
    let store = |offset: u32, value: u32| memory.write_u32(out(offset) & !3, value);
    let mut stored = 0;
    for (from, to) in AXES {
        stored = whole(from);
        store(to, stored);
    }

    let [middle, scale, dead_zone, inner] = [1, 2, 3, 4].map(constant);
    for (_, at) in AXES {
        let value = single(mul(single(sub(axis(at), middle)), scale));
        memory.write_u32(out(at), narrow(value));
        let size = f64::from_bits(widen_single(memory.read_u32(out(at)) & 0x7FFF_FFFF));
        c.set_cr_float(0, size, dead_zone);
        // Written this way round, a NaN counts as inside.
        let outside = size >= dead_zone;
        set_cr1_equal(c, outside);
        if !outside {
            memory.write_u32(out(at), 0);
        }
    }

    let stretch = constant(5);
    [c.gpr[11], c.gpr[12]] = [0x2C, 0x28];
    c.fpr[4] = stretch;
    for (x_at, y_at) in [(0x20, 0x24), (0x28, 0x2C)] {
        let y = axis(y_at);
        let x = axis(x_at);
        let radius = single(root(single(mul_add(x, x, single(mul(y, y))))));
        [c.fpr[5], c.fpr[6]] = [radius, x];
        c.set_cr_float(0, radius, inner);
        let keep = radius <= inner;
        set_cr1_equal(c, keep);
        if !keep {
            let wanted = single(mul(single(sub(radius, dead_zone)), stretch));
            c.fpr[7] = sub(one, wanted);
            let ratio = single(div(select(c.fpr[7], wanted, one), radius));
            memory.write_u32(out(x_at), narrow(single(mul(axis(x_at), ratio))));
            let y = axis(y_at);
            let scaled = single(mul(y, ratio));
            memory.write_u32(out(y_at), narrow(scaled));
            [c.fpr[5], c.fpr[6]] = [scaled, y];
        }
        c.gpr[11] = if keep { y_at } else { x_at }.into();
    }

    let lowest = constant(6);
    for (_, at) in AXES {
        let value = axis(at);
        c.fpr[4] = sub(one, value);
        c.fpr[5] = sub(value, lowest);
        let value = select(c.fpr[5], select(c.fpr[4], value, one), lowest);
        c.fpr[3] = value;
        memory.write_u32(out(at), narrow(value));
    }
    [c.fpr[1], c.fpr[2]] = [one, lowest];

    // What is left in the registers so far. The motion and pressure values, if
    // the controller has any, leave their own.
    let flags_at = controller.wrapping_add(FLAGS) as u32;
    c.set_carry(controller.checked_add(FLAGS).is_none());
    c.gpr[3] = CONSTANTS.into();
    [c.gpr[5], c.gpr[6]] = [output.into(), data.into()];
    [c.gpr[7], c.gpr[8], c.gpr[9]] = [0x20, 4, flags_at.into()];
    c.ctr = 0;
    let flush = c.vscr & NON_JAVA != 0;
    let mut flags = memory.read_u32(flags_at);
    c.gpr[10] = (flags & HAS_PRESSURE).into();
    if flags & HAS_PRESSURE == 0 {
        // Of the axes: the vector registers hold the last one.
        leave_vectors(c, memory, stored, data.wrapping_add(0x0A), None);
    } else {
        let scale = memory.read_u32(CONSTANTS + 28);
        for (from, to) in PRESSURES {
            stored = vector_mul(whole(from), scale, flush);
            store(to, stored);
        }
        leave_vectors(c, memory, stored, data.wrapping_add(0x22), Some((scale, 5, 6)));
        [c.gpr[8], c.gpr[10], c.gpr[11], c.gpr[12]] = [0x30, 0x14, 0x32, 0x34];
        flags = memory.read_u32(flags_at);
    }
    c.gpr[4] = (flags & HAS_MOTION).into();
    c.set_cr0((flags & HAS_MOTION).cmp(&0));
    if flags & HAS_MOTION != 0 {
        let scale = memory.read_u32(CONSTANTS + 32);
        for (from, to) in MOTIONS {
            stored = vector_mul(whole(from), scale, flush);
            store(to, stored);
        }
        leave_vectors(c, memory, stored, data.wrapping_add(0x2E), Some((scale, 6, 5)));
        [c.gpr[3], c.gpr[4], c.gpr[7], c.gpr[8], c.gpr[9]] = [0x3E, 0x5C, 0x58, 0x54, 0x2E];
    }
}

/// The square root; a NaN stays what it is.
fn root(x: f64) -> f64 {
    if x.is_nan() { x } else { x.sqrt() }
}

/// Condition field 1's third bit, which "or equal" conditions are put together in.
fn set_cr1_equal(c: &mut PpuContext, set: bool) {
    c.cr = c.cr & !(1 << 25) | u32::from(set) << 25;
}

/// Leaves v2 to v6 as after a value was converted: the value stored in v2, the 16
/// bytes it was the start of in v3, and the constants. The part of those 16 bytes
/// that lies past a multiple of 16 is loaded by itself, into v4, or if there are
/// `(scale, sign, tail)` constants into the register `tail`.
fn leave_vectors(c: &mut PpuContext, memory: &impl GuestMemory, stored: u32, from: u32, scaled: Option<(u32, usize, usize)>) {
    let splat = |word: u32| VectorRegister(std::array::from_fn(|i| word.to_be_bytes()[i % 4]));
    let mut raw = [0; 16];
    raw[..8].copy_from_slice(&memory.read_u64(from).to_be_bytes());
    raw[8..].copy_from_slice(&memory.read_u64(from.wrapping_add(8)).to_be_bytes());
    let mut tail = raw;
    tail[..16 - from as usize % 16].fill(0);
    c.vr[2] = splat(stored);
    c.vr[3] = VectorRegister(raw);
    match scaled {
        None => c.vr[4] = VectorRegister(tail),
        Some((scale, sign_register, tail_register)) => {
            c.vr[4] = splat(scale);
            c.vr[sign_register] = splat(0x8000_0000);
            c.vr[tail_register] = VectorRegister(tail);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guest::Ram;

    const MANAGER: u32 = 0x1000;
    const OUTPUT: u32 = 0x3000;

    /// Converts pad data given as 16-bit words from offset 4. Returns the outputs.
    fn convert(flags: u32, words: &[u16]) -> Vec<f32> {
        let memory = Ram::new(vec![0; 0x2B_0000]);
        let constants = [1.0, 127.5, 1.0 / 127.5, 0.3, 0.0, 1.0 / 0.6, -1.0, 1.0 / 255.0, 1.0 / 1023.0];
        for (i, value) in constants.into_iter().enumerate() {
            memory.write_u32(CONSTANTS + 4 * i as u32, f32::to_bits(value));
        }
        memory.write_u32(MANAGER + OUTPUTS, 0x2F00);
        memory.write_u32(0x2F04, OUTPUT);
        let controller = MANAGER + 136;
        memory.write_u32(controller + 0x1330, flags);
        for (i, &word) in words.iter().enumerate() {
            memory.write_u16(controller + 0x1338 + 4 + 2 * i as u32, word);
        }
        let mut c = PpuContext::default();
        (c.gpr[1], c.gpr[3], c.gpr[4]) = (0x4000, MANAGER.into(), 1);
        convert_pad_data(&mut c, &memory);
        (0..24).map(|i| f32::from_bits(memory.read_u32(OUTPUT + 4 * i))).collect()
    }

    #[test]
    fn sticks_have_a_dead_zone_and_reach_one_early() {
        let sticks = |x, y| {
            let out = convert(0, &[0, 0, 128, 128, x, y]);
            assert_eq!(out[10..12], [0.0, 0.0], "the other stick");
            (out[8], out[9])
        };
        assert_eq!(sticks(127, 128), (0.0, 0.0));
        assert_eq!(sticks(127 + 38, 127), (0.0, 0.0)); // 0.294
        let (x, y) = sticks(127 + 40, 127); // 0.31
        assert!(x > 0.0 && x < 0.02 && y == 0.0);
        assert_eq!(sticks(255, 128), (1.0, 0.0));
        assert_eq!(sticks(0, 128), (-1.0, 0.0));
        assert_eq!(sticks(127 + 116, 127).0, 1.0); // from 0.9 on
        assert!(sticks(127 + 113, 127).0 < 1.0);
        let (x, y) = sticks(0, 255);
        assert!(x == -y && (y - 0.5f32.sqrt()).abs() < 1e-6, "a corner has length 1");
    }

    #[test]
    fn buttons_are_one_or_as_hard_as_they_are_pressed() {
        let mut words = [0; 22];
        words[..6].copy_from_slice(&[0x0008, 0x0040, 128, 128, 128, 128]);
        let out = convert(0, &words);
        assert_eq!((out[0], out[12], out.iter().filter(|&&v| v != 0.0).count()), (1.0, 1.0, 2));
        words[12] = 51; // 0x1C
        let out = convert(HAS_PRESSURE, &words);
        assert!((out[0] - 0.2).abs() < 1e-6 && out[12] == 1.0);
    }
}
