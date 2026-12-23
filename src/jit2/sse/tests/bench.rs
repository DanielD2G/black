//! cargo test --locked --profile iterate --lib jit2::sse::tests::bench -- --ignored --nocapture
//! Isolate the vector work of one product row and eight audio samples. The
//! hand-coded NEON references know the input range and use paired loads.
//! Neither side includes dispatch, address guards, hashing or the scalar loop.
use super::*;
use std::time::Instant;

const N: u64 = 1 << 20;

fn publish(mut e: Emit) -> flow::Published {
    let start = e.words.len();
    e.imm(7, N);
    let init = e.words.len() - start;
    e.words.rotate_right(init);
    for site in &mut e.sites {
        site.word += init;
    }
    e.emit(0xd10004e7); // SUB x7,x7,#1
    let back = (init as u32).wrapping_sub(e.words.len() as u32);
    e.emit(0xb5000007 | (back & 0x7ffff) << 5); // CBNZ
    flow::publish_once(&e)
}

fn measure(name: &str, bytes: &[u8], native: &[u32]) {
    let e = select(bytes);
    let words = e.words.len();
    let code = [
        publish(e),
        publish(Emit {
            words: native.to_vec(),
            ..Default::default()
        }),
    ];
    let mut times = [[0.; 9]; 2];
    let mut results = [[0u8; 96]; 2];
    for pass in 0..=9 {
        for side in [pass & 1, 1 - (pass & 1)] {
            let mut cpu = Cpu::default();
            cpu.gpr[1] = 16;
            cpu.gpr[2] = 80;
            cpu.ymm[4][..2].copy_from_slice(&floats([511.; 4]));
            cpu.ymm[5][..2].copy_from_slice(&floats([128.; 4]));
            let mem = &mut results[side];
            for (n, v) in mem.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                v.copy_from_slice(&((n as f32 - 8.) * 11.25).to_le_bytes());
            }
            let start = Instant::now();
            // Both programs only touch the five input vectors and the following output.
            unsafe { code[side].run(&mut cpu, mem.as_mut_ptr()) };
            if pass != 0 {
                times[side][pass - 1] = start.elapsed().as_secs_f64() * 1e9 / N as f64;
            }
        }
        assert_eq!(results[0], results[1]);
    }
    let [jit, arm] = times.map(|mut samples| {
        samples.sort_by(f64::total_cmp);
        samples[4]
    });
    eprintln!(
        "{name} {words} vs {} instructions, {jit:.3} vs {arm:.3} ns, {:.2}x, output {:02x?}",
        native.len(),
        jit / arm,
        &results[0][80..]
    );
}

#[test]
#[ignore = "paired ARM64 timing"]
fn vector_loops() {
    measure(
        "matrix row",
        &[
            0x0f, 0x28, 0x00, // movaps xmm0,[rax]
            0x0f, 0x28, 0xc8, 0x0f, 0xc6, 0xc8, 0, 0x0f, 0x59, 0x09, 0x0f, 0x28, 0xd0, 0x0f, 0xc6,
            0xd0, 0x55, 0x0f, 0x59, 0x51, 16, 0x0f, 0x28, 0xd8, 0x0f, 0xc6, 0xd8, 0xaa, 0x0f, 0x59,
            0x59, 32, 0x0f, 0x58, 0xd1, 0x0f, 0xc6, 0xc0, 0xff, 0x0f, 0x59, 0x41, 48, 0x0f, 0x58,
            0xda, 0x0f, 0x58, 0xc3, 0x0f, 0x11, 0x02,
        ],
        &[
            0x3dc00364, 0xad408760, 0xad418f62, // LDR, LDP x2
            0x4f849000, 0x4fa49021, 0x4f849842, 0x4fa49863, // FMUL by lane
            0x4e21d400, 0x4e22d400, 0x4e23d400, 0x3d801760, // FADD x3, STR
        ],
    );
    measure(
        "audio 8",
        &[
            0x0f, 0x28, 0, 0x0f, 0x28, 0x48, 16, 0x0f, 0x28, 0x50, 32, 0x0f, 0x28, 0x58, 48, 0x0f,
            0x59, 0xc4, 0x0f, 0x59, 0xcc, 0x0f, 0x59, 0xd5, 0x0f, 0x59, 0xdd, 0x0f, 0x58, 0xc2,
            0x0f, 0x58, 0xcb, 0xf3, 0x0f, 0x5b, 0xc0, 0xf3, 0x0f, 0x5b, 0xc9, 0x66, 0x0f, 0x6b,
            0xc1, 0x0f, 0x11, 0x02,
        ],
        &[
            0xad400760, 0xad410f62, // LDP x2
            0x6e34dc00, 0x6e34dc21, 0x6e35dc42, 0x6e35dc63, // FMUL x4
            0x4e22d400, 0x4e23d421, 0x4ea1b800, 0x4ea1b821, // FADD x2, FCVTZS x2
            0x0e614800, 0x4e614820, 0x3d801760, // SQXTN, SQXTN2, STR
        ],
    );
}
