// Offline analysis of validated SPIR-V 1.3 from reference_dxil with legacy structurization.
// The caller also validates the output. This does not authorize a GPU dispatch.
mod guard_dxil;
include!("../src/dxil/specialize.rs");

fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    use std::io::{Read, Write};
    let mut args = std::env::args().skip(1);
    let arg = args.next().ok_or("supply DXGI format")?;
    let views = arg == "--views";
    let format = if views { 0 } else { arg.parse()? };
    let (guarded, physical) = match (args.next().as_deref(), args.next()) {
        (None, None) => (false, views),
        _ if views => return Err("view contracts only".into()),
        (Some("--physical"), None) => (false, true),
        (Some("--guarded"), None) => (true, false),
        _ => return Err("expected optional --guarded or --physical".into()),
    };
    let mut bytes = Vec::new();
    std::io::stdin().take(1048577).read_to_end(&mut bytes)?;
    if !bytes.len().is_multiple_of(4) {
        return Err("not a SPIR-V word stream".into());
    }
    let words: Vec<u32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| u32::from_le_bytes(*b))
        .collect();
    let Fixed { mut words, links } = specialize(&words, format, physical, views)?;
    if guarded {
        words = guard_dxil::guard(&words)?;
    }
    for l in links {
        eprintln!("{} {} {}", l.binding, l.word, l.offset)
    }
    let mut out = std::io::stdout().lock();
    for w in words {
        out.write_all(&w.to_le_bytes())?
    }
    Ok(())
}
