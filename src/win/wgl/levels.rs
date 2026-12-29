// ES 2 lacks glGetTexLevelParameter. The EGL share group remembers successful
// definitions by name, so deleting one texture leaves all others untouched.
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct TextureLevels(HashMap<u32, Texture>);

#[derive(Default)]
struct Texture {
    base: [i32; 3],
    // Mip levels can be sparse and defined in any order.
    mips: Vec<(i32, [i32; 3])>,
}

impl TextureLevels {
    pub(super) fn forget(&mut self, ids: &[u32]) {
        for &id in ids {
            if id != 0 {
                self.0.remove(&id);
            }
        }
    }

    pub(super) fn texture(&mut self, (id, level): (u32, i32), data: Option<[i32; 3]>) -> [i32; 3] {
        let texture = if data.is_some() {
            self.0.entry(id).or_default()
        } else if let Some(texture) = self.0.get_mut(&id) {
            texture
        } else {
            return [0; 3];
        };
        let value = if level == 0 {
            &mut texture.base
        } else if let Some((_, value)) = texture.mips.iter_mut().find(|(l, _)| *l == level) {
            value
        } else {
            if let Some(value) = data {
                texture.mips.push((level, value));
            }
            return data.unwrap_or_default();
        };
        if let Some(new) = data {
            *value = new;
        }
        *value
    }
}

#[test]
fn deleting_a_name_forgets_all_its_levels_except_for_the_default_texture() {
    let mut levels = TextureLevels::default();
    for id in [0, 7, 23] {
        for level in [9, 0, 3, 9] {
            levels.texture((id, level), Some([id as i32, level, 1]));
        }
    }
    levels.texture((23, 9), Some([1, 2, 3]));
    levels.forget(&[7, 0, 7, 10]);
    levels.texture((7, 3), Some([4, 5, 6]));
    assert_eq!(levels.texture((7, 0), None), [0; 3]);
    assert_eq!(levels.texture((7, 9), None), [0; 3]);
    assert_eq!(levels.texture((7, 3), None), [4, 5, 6]);
    assert_eq!(levels.texture((23, 9), None), [1, 2, 3]);
    assert_eq!(levels.texture((0, 3), None), [0, 3, 1]);
    assert_eq!(levels.texture((10, 0), None), [0; 3]);
    assert_eq!(levels.0.len(), 3);
}
