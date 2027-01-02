//! A low priority for work that nobody waits for, for the processor and for
//! the disks. What the system refuses stays as it was. A network share, and a
//! file system such as ZFS, pay no attention to it.
#[cfg(unix)]
use tokio::process::Command;

/// So much is added to the priority number. A higher number comes later.
#[cfg(unix)]
const LESS: libc::c_int = 10;

/// Of the calling thread on Linux, and of the whole process elsewhere.
#[cfg(unix)]
fn processor() {
    // SAFETY: both calls take numbers alone. Zero is the caller.
    unsafe {
        let now = libc::getpriority(libc::PRIO_PROCESS as _, 0);
        libc::setpriority(libc::PRIO_PROCESS as _, 0, now + LESS);
    }
}

/// Of the calling thread, and of the threads and programs that it starts.
#[cfg(target_os = "linux")]
fn disk() {
    /// `IOPRIO_WHO_PROCESS`, and best effort with the lowest level.
    const PROCESS: libc::c_int = 1;
    const THIS: libc::c_int = 0;
    const LAST: libc::c_int = (2 << 13) | 7;
    // SAFETY: the call takes numbers alone.
    unsafe {
        libc::syscall(libc::SYS_ioprio_set, PROCESS, THIS, LAST);
    }
}

/// Of the whole process.
#[cfg(target_os = "macos")]
fn disk() {
    // `IOPOL_TYPE_DISK`, `IOPOL_SCOPE_PROCESS` and `IOPOL_UTILITY`.
    const DISK: libc::c_int = 0;
    const PROCESS: libc::c_int = 0;
    const UTILITY: libc::c_int = 4;
    unsafe extern "C" {
        fn setiopolicy_np(
            kind: libc::c_int,
            scope: libc::c_int,
            policy: libc::c_int,
        ) -> libc::c_int;
    }
    // SAFETY: the call takes numbers alone.
    unsafe {
        setiopolicy_np(DISK, PROCESS, UTILITY);
    }
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn disk() {}

/// Lowers the calling thread for good: without rights it cannot go back.
/// Only Linux has this for one thread. Elsewhere it does nothing, as it would
/// change the whole program.
pub fn thread() {
    #[cfg(target_os = "linux")]
    {
        processor();
        disk();
    }
}

/// Lowers a program before it starts, and nothing else. Only Unix has this.
#[cfg(unix)]
pub fn program(command: &mut Command) {
    // SAFETY: between the fork and the start of the program, this makes three
    // system calls and touches no memory.
    unsafe {
        command.pre_exec(|| {
            processor();
            disk();
            Ok(())
        });
    }
}

#[cfg(not(unix))]
pub fn program(_: &mut tokio::process::Command) {}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn own() -> i32 {
        // SAFETY: reads one number.
        unsafe { libc::getpriority(libc::PRIO_PROCESS as _, 0) }
    }

    #[tokio::test]
    async fn a_program_is_lowered_and_this_one_is_not() {
        let before = own();
        let mut ask = Command::new("sh");
        ask.args(["-c", "ps -o ni= -p $$"]);
        program(&mut ask);
        let told = ask.output().await.unwrap().stdout;
        let nice: i32 = String::from_utf8(told).unwrap().trim().parse().unwrap();
        assert!(nice > before, "{nice} is not above {before}");
        assert_eq!(own(), before);
    }

    #[test]
    fn one_thread_leaves_the_others_as_they_are() {
        let before = own();
        let low = std::thread::spawn(|| {
            thread();
            own()
        });
        let low = low.join().unwrap();
        match cfg!(target_os = "linux") {
            true => assert_eq!(low, (before + LESS).min(19)),
            false => assert_eq!(low, before),
        }
        assert_eq!(own(), before);
    }
}
