use super::*;

struct Guest {
    sys: System,
    img: Image,
    cpu: Cpu,
    hwnd: u64,
    dc: u64,
    ptr: u64,
}

impl Guest {
    fn new() -> Self {
        let img = crate::tests::vm(&[0xc3]).image;
        let ptr = img.stack - 4096;
        let mut g = Self {
            sys: System::new(&img),
            img,
            cpu: Cpu::default(),
            hwnd: 0,
            dc: 0,
            ptr,
        };
        g.cpu.gpr[4] = g.img.stack - 512;
        g.img.put64(ptr + 8, g.img.entry).unwrap();
        g.img.put64(ptr + 64, ptr + 96).unwrap();
        g.img.put64(ptr + 96, 0x474c).unwrap();
        let atom = g.win("RegisterClassA", [ptr, 0, 0, 0]);
        assert_ne!(atom, 0);
        g.stack(7, 16);
        g.stack(8, 16);
        g.hwnd = g.win("CreateWindowExA", [0, atom, 0, 0]);
        assert_ne!(g.hwnd, 0);
        g.dc = g.win("GetDC", [g.hwnd, 0, 0, 0]);
        assert_ne!(g.dc, 0);
        g
    }

    fn stack(&mut self, n: u64, value: u64) {
        self.img.put64(self.cpu.gpr[4] + n * 8, value).unwrap();
    }

    fn args(&mut self, args: [u64; 4]) {
        for (reg, value) in [1, 2, 8, 9].into_iter().zip(args) {
            self.cpu.gpr[reg] = value;
        }
    }

    fn win(&mut self, op: &str, args: [u64; 4]) -> u64 {
        self.args(args);
        self.sys.window(op, &self.cpu, &mut self.img).unwrap()
    }

    fn call(&mut self, op: &str, args: [u64; 4]) -> u64 {
        self.args(args);
        self.sys.wgl_call(op, &self.cpu, &mut self.img)
    }

    fn bind(&mut self) -> u64 {
        assert_eq!(self.call("SetPixelFormat", [self.dc, 1, 0, 0]), 1);
        let rc = self.call("wglCreateContext", [self.dc, 0, 0, 0]);
        assert_ne!(rc, 0);
        assert_eq!(self.call("wglMakeCurrent", [self.dc, rc, 0, 0]), 1);
        rc
    }

    fn read(&mut self, rect: [u64; 4], format: u64, ptr: u64) {
        self.stack(5, format);
        self.stack(6, 0x1401);
        self.stack(7, ptr);
        self.call("glReadPixels", rect);
    }
}

#[test]
fn formats_are_window_scoped_and_descriptors_are_bounded() {
    let mut g = Guest::new();
    let (dc, p) = (g.dc, g.ptr);
    let second = g.win("GetDC", [g.hwnd, 0, 0, 0]);
    let memory = g.win("CreateCompatibleDC", [dc, 0, 0, 0]);
    assert_ne!(memory, 0);
    assert_eq!(g.win("WindowFromDC", [memory, 0, 0, 0]), 0);
    assert_eq!(g.win("WindowFromDC", [dc, 0, 0, 0]), g.hwnd);
    assert_eq!(g.win("WindowFromDC", [second, 0, 0, 0]), g.hwnd);
    assert_eq!(g.call("SetPixelFormat", [memory, 1, 0, 0]), 0);
    assert_eq!(g.call("wglCreateContext", [dc, 0, 0, 0]), 0);
    assert_eq!(g.call("DescribePixelFormat", [dc, 0, 0, 0]), 1);
    g.img.put64(p + 40, u64::MAX).unwrap();
    assert_eq!(g.call("DescribePixelFormat", [dc, 1, 39, p]), 0);
    assert_eq!(g.call("DescribePixelFormat", [dc, 1, 80, p]), 1);
    assert_eq!(g.img.read64(p + 40).unwrap(), u64::MAX);
    assert_eq!(g.call("ChoosePixelFormat", [dc, p, 0, 0]), 1);
    assert_eq!(g.call("ChoosePixelFormat", [dc, u64::MAX, 0, 0]), 0);
    let pos = g.img.writable(p, 40).unwrap();
    for i in [0, 2, 4, 8, 26] {
        g.img.mem[pos + i] ^= 2;
        assert_eq!(g.call("ChoosePixelFormat", [dc, p, 0, 0]), 0);
        g.img.mem[pos + i] ^= 2;
    }
    assert_eq!(g.call("wglSetPixelFormat", [dc, 1, 0, 0]), 1);
    assert_eq!(g.call("GetPixelFormat", [second, 0, 0, 0]), 1);
    assert_eq!(g.win("ReleaseDC", [g.hwnd, dc, 0, 0]), 1);
    assert_eq!(g.win("WindowFromDC", [dc, 0, 0, 0]), 0);
    assert_eq!(g.win("WindowFromDC", [second, 0, 0, 0]), g.hwnd);
    assert_eq!(g.call("GetPixelFormat", [dc, 0, 0, 0]), 0);
    assert_eq!(g.call("GetPixelFormat", [second, 0, 0, 0]), 1);
}

#[test]
fn busy_owner_failed_binding_and_thread_exit() {
    let mut g = Guest::new();
    let main = g.img.tid;
    let first = g.bind();
    g.sys.sync.thread(0x3002);
    g.img.tid = 2;
    assert_eq!(g.call("wglGetCurrentContext", [0; 4]), 0);
    let second = g.bind();
    for (op, a, b) in [
        ("wglMakeCurrent", g.dc, first),
        ("wglDeleteContext", first, 0),
    ] {
        assert_eq!(g.call(op, [a, b, 0, 0]), 0);
        assert_eq!(g.img.read64(g.img.teb + 0x68).unwrap() as u32, 170);
        assert_eq!(g.call("wglGetCurrentContext", [0; 4]), second);
    }
    g.call("glEnd", [0; 4]);
    g.img.tid = main;
    assert_eq!(g.call("glGetError", [0; 4]), 0);
    assert_eq!(g.call("wglMakeCurrent", [0, first, 0, 0]), 0);
    assert_eq!(g.call("wglGetCurrentContext", [0; 4]), first);
    g.sys.sync.exit_thread(2, 0);
    assert_eq!(g.call("wglMakeCurrent", [g.dc, second, 0, 0]), 1);
    assert_eq!(g.call("glGetError", [0; 4]), 0x502);
    assert_eq!(g.call("wglDeleteContext", [second, 0, 0, 0]), 1);
    assert_eq!(g.call("wglGetCurrentDC", [0; 4]), 0);
    assert_eq!(g.call("wglMakeCurrent", [g.dc, second, 0, 0]), 0);
    assert_eq!(g.call("wglDeleteContext", [first, 0, 0, 0]), 1);
}

#[test]
fn extensions_have_only_guest_addresses_and_need_a_context() {
    let mut g = Guest::new();
    let p = g.ptr;
    let name = b"glBlendColorEXT\0";
    let off = g.img.writable(p, 128).unwrap();
    g.img.mem[off..off + name.len()].copy_from_slice(name);
    let lookup = "wglGetProcAddress";
    assert_eq!(g.call(lookup, [p, 0, 0, 0]), 0);
    g.bind();
    let module = g.sys.module("opengl32.dll").unwrap();
    for (op, available) in [
        ("glVertex3f", true),
        ("glBlendColorEXT", false),
        ("glBindTexture", true),
        ("wglCreateContextAttribsARB", false),
    ] {
        assert_eq!(
            g.sys.resolve(&g.img, module, op.into()).unwrap() != 0,
            available
        );
    }
    let addr = g.call(lookup, [p, 0, 0, 0]);
    assert_eq!(
        g.sys.functions[&addr].as_ref(),
        "opengl32.dll!glBlendColorEXT"
    );
    assert_eq!(addr, g.call(lookup, [p, 0, 0, 0]));
    g.img.mem[off..off + 128].fill(65);
    assert_eq!(g.call(lookup, [p, 0, 0, 0]), 0);
    assert_eq!(g.call(lookup, [u64::MAX, 0, 0, 0]), 0);
    let v = g.call("glGetString", [0x1f02, 0, 0, 0]);
    assert_ne!(v, 0);
    assert_eq!(v, g.call("glGetString", [0x1f02, 0, 0, 0]));
    assert!(
        crate::win::byte_string(&g.img, v, 128, None)
            .unwrap()
            .starts_with(b"1.1 Black")
    );
}

#[test]
fn triangle_interpolates_and_swap_flips_to_gdi_after_resize() {
    let mut g = Guest::new();
    g.bind();
    g.call("glClear", [0x4000, 0, 0, 0]);
    g.call("glBegin", [4, 0, 0, 0]);
    for (color, x, y) in [
        ([255, 0, 0, 0], -1, -1),
        ([0, 255, 0, 0], 1, -1),
        ([0, 0, 255, 0], -1, 1),
    ] {
        g.call("glColor3ub", color);
        g.call("glVertex2i", [x as u64, y as u64, 0, 0]);
    }
    g.call("glEnd", [0; 4]);
    g.read([3, 3, 1, 1], 0x1908, g.ptr);
    assert_eq!(g.call("glGetError", [0; 4]), 0);
    let pixel = g.img.read64(g.ptr).unwrap() as u32;
    for (channel, expected) in pixel.to_le_bytes().into_iter().zip([143, 56, 56, 255]) {
        assert!(channel.abs_diff(expected) <= 1, "{pixel:08x}");
    }
    assert_eq!(g.call("SwapBuffers", [g.dc, 0, 0, 0]), 1);
    assert_eq!(
        g.win("GetPixel", [g.dc, 3, 12, 0]),
        u64::from(pixel & 0xffffff)
    );
    assert_eq!(g.win("GetPixel", [g.dc, 3, 1, 0]), 0);
    g.stack(5, 6);
    g.stack(6, 0);
    assert_eq!(g.win("MoveWindow", [g.hwnd, 0, 0, 8]), 1);
    g.cpu.ymm[1][0] = 1f32.to_bits().into();
    g.call("glClearColor", [0; 4]);
    g.call("glClear", [0x4000, 0, 0, 0]);
    assert_eq!(g.call("wglSwapBuffers", [g.dc, 0, 0, 0]), 1);
    assert_eq!(g.win("GetPixel", [g.dc, 7, 5, 0]), 0xff00);
    assert_eq!(g.win("GetPixel", [g.dc, 7, 6, 0]), u32::MAX as u64);
}

#[test]
fn readback_checks_all_rows_before_writing_and_preserves_padding() {
    let mut g = Guest::new();
    g.bind();
    let p = g.ptr;
    g.cpu.ymm[0][0] = 1f32.to_bits().into();
    g.call("glClearColor", [0; 4]);
    g.call("glClear", [0x4000, 0, 0, 0]);
    g.img.put64(p, u64::MAX).unwrap();
    g.read([0, 0, 1, 2], 0x1907, p);
    assert_eq!(g.img.read64(p).unwrap(), 0xff0000ff_ff0000ff);
    g.call("glPixelStorei", [0x0d05, 1, 0, 0]);
    g.read([0, 0, 1, 2], 0x80e0, p);
    assert_eq!(g.img.read64(p).unwrap(), 0xff00ff00_00ff0000);
    let end = g.img.base + g.img.main_len as u64 - 4;
    g.img.put64(end - 4, u64::MAX).unwrap();
    for (rect, format, dest, error) in [
        ([0, 0, 1, 2], 0x1908, end, 0x502),
        ([0, 0, 1, 1], 0x1908, u64::MAX, 0x502),
        ([0, 0, 1, 1], 0xdead, p, 0x500),
        ([0, 0, u64::MAX, 1], 0x1908, p, 0x501),
        ([0, 0, i32::MAX as u64, i32::MAX as u64], 0x1908, p, 0x505),
    ] {
        g.read(rect, format, dest);
        assert_eq!(g.call("glGetError", [0; 4]), error);
        assert_eq!(g.img.read64(end - 4).unwrap(), u64::MAX);
        assert_eq!(g.call("glGetError", [0; 4]), 0);
    }
    g.call("glLoadMatrixf", [end, 0, 0, 0]);
    assert_eq!(g.call("glGetError", [0; 4]), 0x502);
    g.cpu.gpr[4] = u64::MAX;
    g.call("glReadPixels", [0, 0, 1, 1]);
    assert_eq!(g.call("glGetError", [0; 4]), 0x502);
}

#[test]
fn depth_stencil_and_clipped_readback_use_the_bound_frame() {
    let mut g = Guest::new();
    let rc = g.bind();
    let p = g.ptr;
    for (key, value) in [(0xd52, 8), (0xd55, 8), (0xd56, 24), (0xd57, 8), (0xc32, 1)] {
        g.call("glGetIntegerv", [key, p, 0, 0]);
        assert_eq!(g.img.read64(p).unwrap() as u32, value, "{key:#x}");
    }
    g.cpu.ymm[0][0] = 0.25f64.to_bits();
    g.call("glClearDepth", [0; 4]);
    g.call("glClearStencil", [73, 0, 0, 0]);
    g.call("glClear", [0x4100 | 0x400, 0, 0, 0]);
    g.stack(5, 0x1902);
    g.stack(6, 0x1406);
    g.stack(7, p);
    g.call("glReadPixels", [0, 0, 1, 1]);
    assert!((f32::from_bits(g.img.read64(p).unwrap() as u32) - 0.25).abs() < 0.000001);
    g.img.put64(p, u64::MAX).unwrap();
    g.read([u64::MAX, 15, 3, 2], 0x1901, p);
    assert_eq!(g.img.read64(p).unwrap(), 0xffff_ffff_ff49_49ff);
    assert_eq!(g.call("glGetError", [0; 4]), 0);
    g.call("glEnable", [u32::MAX as u64, 0, 0, 0]);
    assert_eq!(g.call("SwapBuffers", [g.dc, 0, 0, 0]), 1);
    assert_eq!(g.call("glGetError", [0; 4]), 0x500);
    assert_eq!(g.call("wglMakeCurrent", [0; 4]), 1);
    assert_eq!(g.call("SwapBuffers", [g.dc, 0, 0, 0]), 1);
    assert_eq!(g.call("wglDeleteContext", [rc, 0, 0, 0]), 1);
}

#[test]
fn programmable_triangle_checks_client_arrays_and_draws_into_a_texture() {
    let mut g = Guest::new();
    g.bind();
    let p = g.ptr + 256;
    let bytes = |g: &mut Guest, data: &[u8]| {
        let off = g.img.writable(p, data.len()).unwrap();
        g.img.mem[off..off + data.len()].copy_from_slice(data);
    };
    bytes(&mut g, b"glCreateShader\0");
    assert_ne!(g.call("wglGetProcAddress", [p, 0, 0, 0]), 0);
    let program = g.call("glCreateProgram", [0; 4]);
    assert_ne!(program, 0);
    for (kind, source) in [
        (
            0x8b31,
            "#version 120\nattribute vec2 pos; void main() {gl_Position=vec4(pos,0.,1.);}\0",
        ),
        (
            0x8b30,
            "#version 120\nuniform vec4 color; void main(){gl_FragColor=color;}\0",
        ),
    ] {
        bytes(&mut g, source.as_bytes());
        g.img.put64(p - 16, p).unwrap();
        let shader = g.call("glCreateShader", [kind, 0, 0, 0]);
        assert_ne!(shader, 0);
        g.call("glShaderSource", [shader, 1, p - 16, 0]);
        g.call("glCompileShader", [shader, 0, 0, 0]);
        g.call("glGetShaderiv", [shader, 0x8b81, p - 8, 0]);
        assert_eq!(g.img.read32(p - 8), Ok(1));
        g.call("glAttachShader", [program, shader, 0, 0]);
        g.call("glDeleteShader", [shader, 0, 0, 0]);
    }
    g.call("glLinkProgram", [program, 0, 0, 0]);
    g.call("glGetProgramiv", [program, 0x8b82, p - 8, 0]);
    assert_eq!(g.img.read32(p - 8), Ok(1));
    g.call("glUseProgram", [program, 0, 0, 0]);
    g.stack(5, p - 16);
    g.stack(6, p - 12);
    g.stack(7, p);
    for (op, expected, kind) in [
        ("glGetActiveAttrib", "pos", 0x8b50),
        ("glGetActiveUniform", "color", 0x8b52),
    ] {
        g.call(op, [program, 0, 24, p - 8]);
        assert_eq!(g.img.read32(p - 8), Ok(expected.len() as u32));
        assert_eq!(g.img.read32(p - 16), Ok(1));
        assert_eq!(g.img.read32(p - 12), Ok(kind));
        assert_eq!(
            crate::win::byte_string(&g.img, p, 24, None).unwrap(),
            expected.as_bytes()
        );
    }
    bytes(&mut g, b"pos\0");
    let attr = g.call("glGetAttribLocation", [program, p, 0, 0]);
    bytes(&mut g, b"color\0");
    let color = g.call("glGetUniformLocation", [program, p, 0, 0]);
    assert!(attr < 32 && color < 0x80000000);
    for (i, v) in [0.25f32, 0.5, 1.0].into_iter().enumerate() {
        g.cpu.ymm[i + 1][0] = v.to_bits() as u64;
    }
    g.stack(5, 1f32.to_bits() as u64);
    g.call("glUniform4f", [color, 0, 0, 0]);
    g.call("glGenTextures", [1, p, 0, 0]);
    let tex = g.img.read32(p).unwrap() as u64;
    g.call("glBindTexture", [0xde1, tex, 0, 0]);
    for (i, v) in [16, 0, 0x1908, 0x1401, 0].into_iter().enumerate() {
        g.stack(5 + i as u64, v);
    }
    g.call("glTexImage2D", [0xde1, 0, 0x1908, 16]);
    g.call("glGenFramebuffers", [1, p, 0, 0]);
    let fb = g.img.read32(p).unwrap() as u64;
    assert_ne!(fb, 0);
    g.call("glBindFramebuffer", [0x8d40, fb, 0, 0]);
    g.stack(5, 0);
    g.call("glFramebufferTexture2D", [0x8d40, 0x8ce0, 0xde1, tex]);
    assert_eq!(
        g.call("glCheckFramebufferStatus", [0x8d40, 0, 0, 0]),
        0x8cd5
    );
    assert_eq!(g.call("glGetError", [0; 4]), 0);
    g.call("glEnableVertexAttribArray", [attr, 0, 0, 0]);
    g.stack(6, u64::MAX);
    g.call("glVertexAttribPointer", [attr, 2, 0x1406, 0]);
    g.call("glDrawArrays", [4, 0, 3, 0]);
    assert_eq!(g.call("glGetError", [0; 4]), 0x502);
    for (i, v) in [-1f32, -1., 3., -1., -1., 3.].into_iter().enumerate() {
        g.img.put32(p + 4 * i as u64, v.to_bits()).unwrap();
    }
    g.stack(6, p);
    g.call("glVertexAttribPointer", [attr, 2, 0x1406, 0]);
    g.img.put32(p + 48, 0x20100).unwrap();
    for indexed in [false, true] {
        g.call("glClear", [0x4000, 0, 0, 0]);
        if indexed {
            g.call("glUniform4fv", [color, 1, u64::MAX, 0]);
            assert_eq!(g.call("glGetError", [0; 4]), 0x502);
            for (i, v) in [1f32, 0.5, 0.25, 1.0].into_iter().enumerate() {
                g.img.put32(p + 81 + 4 * i as u64, v.to_bits()).unwrap();
            }
            g.call("glUniform4fv", [color, 1, p + 81, 0]);
            g.call("glDrawElements", [4, 3, 0x1401, p + 48]);
        } else {
            g.call("glDrawArrays", [4, 0, 3, 0]);
        }
        g.read([7, 7, 1, 1], 0x1908, p + 64);
        assert_eq!(g.call("glGetError", [0; 4]), 0);
        let pixel = g.img.read32(p + 64).unwrap().to_le_bytes();
        let want = if indexed {
            [255, 128, 64, 255]
        } else {
            [64, 128, 255, 255]
        };
        for (c, expected) in pixel.into_iter().zip(want) {
            assert!(c.abs_diff(expected) <= 1, "{pixel:?}");
        }
    }
    g.call("glBindFramebuffer", [0x8d40, 0, 0, 0]);
    assert_eq!(
        g.call("glCheckFramebufferStatus", [0x8d40, 0, 0, 0]),
        0x8cd5
    );
}

#[test]
fn float_texture_parameters_use_one_word_or_four_for_the_border() {
    let mut g = Guest::new();
    g.bind();
    let p = g.ptr + 257;
    let target = 0xde1;
    g.call("glGenTextures", [1, p, 0, 0]);
    let texture = u64::from(g.img.read32(p).unwrap());
    g.call("glBindTexture", [target, texture, 0, 0]);
    for (key, values) in [
        (0x2800, &[9728f32][..]),
        (0x1004, &[0.25f32, 0.5, 0.75, 1.][..]),
    ] {
        for (i, v) in values.iter().enumerate() {
            g.img.put32(p + 4 * i as u64, v.to_bits()).unwrap();
        }
        g.call("glTexParameterfv", [target, key, p, 0]);
        for i in 0..5 {
            g.img.put32(p + 4 * i, u32::MAX).unwrap();
        }
        g.call("glGetTexParameterfv", [target, key, p, 0]);
        assert_eq!(g.call("glGetError", [0; 4]), 0);
        for (i, v) in values.iter().enumerate() {
            assert_eq!(g.img.read32(p + 4 * i as u64), Ok(v.to_bits()));
        }
        assert_eq!(g.img.read32(p + 4 * values.len() as u64), Ok(u32::MAX));
    }
    g.call("glTexParameterfv", [target, 0x1004, u64::MAX, 0]);
    assert_eq!(g.call("glGetError", [0; 4]), 0x502);
}

#[test]
fn unpack_offsets_and_row_lengths_apply_to_the_snapshot_not_guest_addresses() {
    let mut g = Guest::new();
    g.bind();
    let p = g.ptr + 256;
    let target = 0x88ec;
    g.call("glGenBuffers", [1, p, 0, 0]);
    let id = u64::from(g.img.read32(p).unwrap());
    assert_ne!(id, 0);
    assert_eq!(g.call("glIsBuffer", [id, 0, 0, 0]), 0);
    g.call("glBindBuffer", [target, id, 0, 0]);
    assert_eq!(g.call("glIsBuffer", [id, 0, 0, 0]), 1);
    g.call("glGetIntegerv", [0x88ef, p + 8, 0, 0]);
    assert_eq!(g.img.read32(p + 8), Ok(id as u32));
    for (i, v) in [0xff0000ff, 0xff00ff00, 0xabad1dea, 0xffff0000, 0xffffffff]
        .into_iter()
        .enumerate()
    {
        g.img.put32(p + 16 + 4 * i as u64, v).unwrap();
    }
    g.call("glBufferData", [target, 20, p + 16, 0x88e4]);
    g.img.put64(p + 16, 0).unwrap();
    g.call("glGenTextures", [1, p + 4, 0, 0]);
    let tex = u64::from(g.img.read32(p + 4).unwrap());
    g.call("glBindTexture", [0xde1, tex, 0, 0]);
    g.call("glPixelStorei", [0xcf2, 3, 0, 0]);
    for (i, v) in [2, 0, 0x1908, 0x1401, 1].into_iter().enumerate() {
        g.stack(i as u64 + 5, v);
    }
    g.call("glTexImage2D", [0xde1, 0, 0x1908, 2]);
    assert_eq!(g.call("glGetError", [0; 4]), 0x502);
    g.stack(9, 0);
    g.call("glTexImage2D", [0xde1, 0, 0x1908, 2]);
    assert_eq!(g.call("glGetError", [0; 4]), 0);
    assert_eq!(g.call("glUnmapBuffer", [target, 0, 0, 0]), 0);
    assert_eq!(g.call("glGetError", [0; 4]), 0x502);
    g.call("glDeleteBuffers", [1, p, 0, 0]);
    g.call("glGetIntegerv", [0x88ef, p + 8, 0, 0]);
    assert_eq!(g.img.read32(p + 8), Ok(0));
    assert_eq!(g.call("glIsBuffer", [id, 0, 0, 0]), 0);
    g.call("glGenFramebuffers", [1, p, 0, 0]);
    let fb = u64::from(g.img.read32(p).unwrap());
    g.call("glBindFramebuffer", [0x8d40, fb, 0, 0]);
    g.stack(5, 0);
    g.call("glFramebufferTexture2D", [0x8d40, 0x8ce0, 0xde1, tex]);
    g.read([0, 0, 2, 2], 0x1908, p + 64);
    assert_eq!(g.call("glGetError", [0; 4]), 0);
    assert_eq!(g.img.read64(p + 64), Ok(0xff00ff00_ff0000ff));
    assert_eq!(g.img.read64(p + 72), Ok(0xffffffff_ffff0000));
}
