use super::*;

const BAD_ID: u64 = 2;
const BAD_HANDLE: u64 = 5;
const NO_DRIVER: u64 = 6;
const BAD_ERROR: u64 = 9;
const BAD_PARAM: u64 = 11;

fn error_text(code: u32) -> Option<&'static str> {
    Some(match code {
        0 => "No error.",
        1 => "Audio operation failed.",
        2 => "Invalid audio device identifier.",
        3 => "Audio driver could not be enabled.",
        4 => "Audio device is already allocated.",
        5 => "Invalid audio handle.",
        6 => "No audio driver is available.",
        7 => "Insufficient memory for audio.",
        8 => "Audio operation is not supported.",
        9 => "Invalid multimedia error number.",
        10 => "Invalid multimedia flags.",
        11 => "Invalid multimedia parameter.",
        12 => "Audio device handle is busy.",
        13 => "Invalid multimedia alias.",
        14 => "Invalid registry database.",
        15 => "Registry key not found.",
        16 => "Registry read failed.",
        17 => "Registry write failed.",
        18 => "Registry key deletion failed.",
        19 => "Registry value not found.",
        20 => "No driver callback.",
        21 => "Additional multimedia data is available.",
        32 => "Unsupported waveform format.",
        33 => "Audio buffers are still playing.",
        34 => "Wave header is not prepared.",
        35 => "Synchronous audio device required.",
        _ => return None,
    })
}

fn describe(img: &mut Image, code: u32, out: u64, n: u32, wide: bool) -> u64 {
    if out == 0 {
        return BAD_PARAM;
    }
    if n == 0 {
        return 0;
    }
    let Some(text) = error_text(code) else {
        return BAD_ERROR;
    };
    let len = text.len().min(n as usize - 1);
    let bytes = (len + 1) * if wide { 2 } else { 1 };
    let Ok(i) = img.writable(out, bytes) else {
        return BAD_PARAM;
    };
    let dst = &mut img.mem[i..i + bytes];
    if wide {
        for (d, c) in dst
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(text.bytes().take(len).chain([0]))
        {
            *d = [c, 0];
        }
    } else {
        dst[..len].copy_from_slice(&text.as_bytes()[..len]);
        dst[len] = 0;
    }
    if len == 0 { BAD_ERROR } else { 0 }
}

pub(in crate::win) fn wave_query(op: &str, cpu: &Cpu, img: &mut Image) -> Result<u64> {
    let [a, b, c] = [cpu.gpr[1], cpu.gpr[2], cpu.gpr[8]];
    Ok(match op {
        "waveInGetErrorTextA"
        | "waveInGetErrorTextW"
        | "waveOutGetErrorTextA"
        | "waveOutGetErrorTextW" => describe(img, a as u32, b, c as u32, op.ends_with('W')),
        "waveInGetNumDevs" => 0,
        "waveInGetDevCapsA" | "waveInGetDevCapsW" => {
            if b == 0 {
                BAD_PARAM
            } else if a as u32 == u32::MAX {
                NO_DRIVER
            } else {
                BAD_ID
            }
        }
        "waveInOpen" => {
            let flags = img.read64(cpu.gpr[4] + 48)? as u32;
            if a == 0 && flags & 1 == 0 || c == 0 {
                BAD_PARAM
            } else if b as u32 == u32::MAX {
                NO_DRIVER
            } else {
                BAD_ID
            }
        }
        "waveInPrepareHeader" | "waveInUnprepareHeader" | "waveInAddBuffer"
            if b == 0 || (c as u32 as usize) < super::wave::layout()[2] =>
        {
            BAD_PARAM
        }
        "waveInClose"
        | "waveInPrepareHeader"
        | "waveInUnprepareHeader"
        | "waveInAddBuffer"
        | "waveInStart"
        | "waveInStop"
        | "waveInReset"
        | "waveInGetID"
        | "waveInGetPosition" => BAD_HANDLE,
        _ => return Err("unknown waveform query".into()),
    })
}

#[test]
fn error_text_checks_width_length_and_guest_access() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let p = img.stack - 32;
    img.put64(p, u64::MAX).unwrap();
    assert_eq!(describe(&mut img, 32, p, 3, true), 0);
    assert_eq!(img.read64(p), Ok(0xffff_0000_006e_0055));
    assert_eq!(describe(&mut img, 6, p, 1, false), BAD_ERROR);
    assert_eq!(img.read64(p), Ok(0xffff_0000_006e_0000));
    assert_eq!(describe(&mut img, 0xffff, p, 1, true), BAD_ERROR);
    assert_eq!(describe(&mut img, 6, u64::MAX, 0, false), 0);
    assert_eq!(describe(&mut img, 6, 0, 0, false), BAD_PARAM);
    assert_eq!(describe(&mut img, 6, u64::MAX, u32::MAX, false), BAD_PARAM);
}
