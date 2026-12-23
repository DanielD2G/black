use super::{Cpu, Handler, UCRT};
use crate::win::{byte_classify, byte_import};

pub(super) fn resolve(name: &str) -> Option<Handler> {
    let (dll, op) = byte_import(name)?;
    // Validate the actual contract (including private aliases) once. Every
    // supported operation shares the UCRT implementation for valid inputs.
    byte_classify(dll, op, 0, 0)?;
    macro_rules! handlers {
        ($($symbol:literal),+ $(,)?) => {
            match op {
                $($symbol => {
                    extern "C" fn call(cpu: &mut Cpu) -> u32 {
                        let Some(value) = byte_classify(UCRT, $symbol, cpu.gpr[1], cpu.gpr[2]) else {
                            // Out-of-range case conversions need the original frame.
                            return 1;
                        };
                        cpu.gpr[0] = value;
                        0
                    }
                    Some(call)
                })+
                _ => None,
            }
        };
    }
    handlers! {
        "isspace", "isalpha", "isalnum", "isblank", "iscntrl", "isdigit", "isgraph",
        "islower", "isprint", "ispunct", "isupper", "isxdigit", "isascii", "__isascii",
        "_isctype", "__iscsym", "__iscsymf", "__toascii", "_tolower", "_toupper",
        "tolower", "toupper",
    }
}
