//! Accept the UI verdict, the unmodified frame and the name of each test
//! over a private pipe. Verify both the verdict and the absence of a trap.
use std::io::{self, Read};

#[link(name = "ad_core")]
unsafe extern "C" {
    fn ad_kernel_abi(revision: u64) -> u32;
    fn ad_preview_asset(kind: u8, data: *const u8, len: usize) -> u64;
    fn blood_thread_enter() -> i32;
    fn blood_thread_leave();
    fn blood_last_trap_code() -> i32;
}

fn call<T>(f: impl FnOnce() -> T) -> T {
    // SAFETY: this runner enters and leaves the runtime on its only thread.
    unsafe {
        assert_eq!(blood_thread_enter(), 0);
        let result = f();
        let trap = blood_last_trap_code();
        blood_thread_leave();
        assert_eq!(trap, 0, "unexpected kernel trap");
        result
    }
}

fn main() -> io::Result<()> {
    let revision = u64::from_str_radix(&std::env::args().nth(1).unwrap(), 16).unwrap();
    // SAFETY: the compatibility probe takes a scalar and retains nothing.
    assert_eq!(
        call(|| unsafe { ad_kernel_abi(revision) }),
        1,
        "header and DLL disagree"
    );
    let mut pipe = io::stdin().lock();
    let mut frame = Vec::<u8>::new();
    let mut tested = 0;
    let mut failures = 0;
    loop {
        let mut header = [0; 6];
        pipe.read_exact(&mut header)?;
        let len = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        if len == 0 {
            break;
        }
        assert!(len <= (32 << 20) + 1024);
        let mut name = vec![0u8; header[4] as usize];
        pipe.read_exact(&mut name)?;
        frame.resize(len, 0);
        pipe.read_exact(&mut frame)?;
        let start = 4 + u32::from_le_bytes(frame[..4].try_into().unwrap()) as usize;
        let raw = &frame[start..];
        // SAFETY: the borrowed byte view points inside this initialized frame
        // and remains alive for the synchronous call. Raw data can be unaligned.
        let retained = call(|| unsafe { ad_preview_asset(1, raw.as_ptr(), raw.len()) });
        assert!(retained == 0 || retained == raw.len() as u64);
        let result = u32::from(retained != 0);
        if result != u32::from(header[5]) {
            if failures < 10 {
                eprintln!(
                    "{} (raw {} bytes): expected {}, got {result}",
                    String::from_utf8_lossy(&name),
                    raw.len(),
                    header[5]
                );
            }
            failures += 1;
        }
        tested += 1;
    }
    assert!(tested > 0);
    println!("DLL checked {tested} cases, {failures} mismatches, no traps");
    assert_eq!(failures, 0);
    Ok(())
}
