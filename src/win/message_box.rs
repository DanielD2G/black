use super::*;

/// The text of a box in one line, without the title when the text says it already.
fn line(title: &str, text: &str) -> String {
    let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let (title, text) = (words(title), words(text));
    if title.is_empty() || text.starts_with(&title) {
        text
    } else {
        format!("{title}: {text}")
    }
}

/// Puts a text over the picture, while the program goes on.
#[cfg(all(target_os = "android", not(test)))]
fn notify(text: &str) {
    unsafe extern "C" {
        fn black_local_notice(text: *const u16, units: usize) -> i32;
    }
    let units: Vec<u16> = text.encode_utf16().collect();
    unsafe { black_local_notice(units.as_ptr(), units.len()) };
}

#[cfg(test)]
thread_local! {
    #[cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]
    static NOTICES: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(any(test, not(target_os = "android")))]
fn notify(_text: &str) {
    #[cfg(test)]
    NOTICES.with_borrow_mut(|n| n.push(_text.into()));
}

/// Answers a box at once: accepts the informational ones and declines the prompts. The player
/// still reads the errors, which usually explain why the program closes next.
pub(super) fn show(img: &mut Image, op: &str, [text, title, style]: [u64; 3]) -> Result<u64> {
    let answer = match style & 15 {
        0 => 1,
        1 | 3 | 5 | 6 => 2,
        2 => 3,
        4 => 7,
        _ => return fail(img, 87),
    };
    let wide = op.ends_with('W');
    let read = |ptr: u64| (ptr > 65535).then(|| string(img, ptr, wide).ok()).flatten();
    if let Some(text) = read(text) {
        eprintln!("guest {op} {text:?}");
        const ERROR: u64 = 0x10;
        if style & 0xf0 == ERROR {
            let text = line(&read(title).unwrap_or_default(), &text);
            eprintln!("Error: {text}");
            notify(&text);
        }
    }
    Ok(answer)
}

fn fail(img: &mut Image, code: u32) -> Result<u64> {
    set_error(img, code)?;
    Ok(0)
}

#[test]
fn only_errors_reach_the_player_and_every_box_has_an_answer() {
    let mut img = crate::tests::vm(&[0xc3]).image;
    let (text, title) = (img.stack - 512, img.stack - 256);
    paths::write(&mut img, text, "Out of\r\n  video memory.", true, 24).unwrap();
    paths::write(&mut img, title, "Game", true, 4).unwrap();
    let mut ask =
        |style, title| nls::invoke(&mut img, "user32.dll!MessageBoxW", &[0, text, title, style]).0;
    assert_eq!(ask(0x10, title), 1);
    assert_eq!(ask(0x10010, 0), 1);
    // A question, a warning and information.
    assert_eq!(ask(0x24, title), 7);
    assert_eq!(ask(0x31, title), 2);
    assert_eq!(ask(0x40, title), 1);
    assert_eq!(ask(0x1f, title), 0);
    assert_eq!(
        NOTICES.take(),
        ["Game: Out of video memory.", "Out of video memory."]
    );
    assert_eq!(line("Fatal error", " Fatal error: x"), "Fatal error: x");
}
